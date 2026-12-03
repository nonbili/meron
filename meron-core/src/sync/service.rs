//! Serializes store operations and database exchanges on the blocking pool.
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, anyhow, ensure};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::{
    runtime::Handle,
    sync::{mpsc, oneshot, watch},
};
use zeroize::Zeroizing;

use crate::{engine::Engine, secrets::Secrets, store};

use super::{
    AccountDirectoryEntry, Choices, DeviceDirectory, FolderStore, InvitePayload, Platform, Replica,
    Store, StoreLocation,
    crypto::{self, PrivateKeys},
    deactivate, folder,
    group::Group,
    log,
    replica::{ACTIVE_DEVICE, ExchangeOptions, FORWARDING_DEVICE, current_choices, last_mark},
    silently,
    webdav::{ErrorKind, ProxyMode, WebDavStore},
};

const CONFIG: &str = "sync.folder_config";
const STATE: &str = "sync.folder_state";
const SYNC_INTERVAL: Duration = Duration::from_secs(120);
const DEBOUNCE: Duration = Duration::from_secs(2);
/// Mobile syncs only on demand, so a failed pass (for example while offline)
/// is retried on this interval until one succeeds.
const RETRY_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize)]
pub struct SyncStatus {
    pub enabled: bool,
    pub folder_path: Option<PathBuf>,
    pub transport_kind: Option<TransportKind>,
    pub webdav_url: Option<String>,
    pub webdav_username: Option<String>,
    pub webdav_proxy: Option<ProxyMode>,
    pub error_kind: Option<ErrorKind>,
    pub group_id: Option<String>,
    pub device_id: Option<String>,
    pub device_name: Option<String>,
    pub last_sync_ms: Option<u64>,
    pub last_error: Option<String>,
    pub waiting_for_confirmation: bool,
    pub waiting_for: Option<String>,
    pub removed: bool,
}

#[derive(Serialize)]
pub struct SyncInvite {
    pub payload: InvitePayload,
    pub join_code: String,
    pub expires_ms: u64,
}

#[derive(Serialize)]
pub struct SyncDevice {
    pub device_id: String,
    pub name: String,
    pub platform: Option<Platform>,
    pub this_device: bool,
    pub last_sync_ms: Option<u64>,
    pub choices: Option<Choices>,
    pub pending: bool,
}

#[derive(Serialize)]
pub struct SyncAccount {
    pub device_id: String,
    pub device_name: String,
    #[serde(flatten)]
    pub account: AccountDirectoryEntry,
}

#[derive(Deserialize, Serialize)]
pub struct SyncChoices {
    pub choices: Choices,
    pub forwarding_device: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportKind {
    Folder,
    Webdav,
}

#[derive(Deserialize)]
pub struct WebDavCredentials {
    pub url: String,
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub proxy: ProxyMode,
}

pub enum SyncTarget {
    Folder(PathBuf),
    Webdav(WebDavCredentials),
}

pub enum SyncCommand {
    Enable {
        target: SyncTarget,
        device_name: String,
    },
    Disable,
    Join {
        target: Option<SyncTarget>,
        device_name: String,
        payload: InvitePayload,
    },
    Invite {
        include_password: bool,
    },
    UpdateWebDavPassword {
        password: String,
    },
    SetWebDavProxy {
        proxy: ProxyMode,
    },
    Devices,
    RemoveDevice {
        device_id: String,
    },
    GetChoices,
    SetChoices {
        choices: Choices,
        forwarding_device: Option<Option<String>>,
    },
    AccountsDirectory,
    Now,
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum SyncReply {
    Status(SyncStatus),
    Invite(SyncInvite),
    Choices(SyncChoices),
    Devices { devices: Vec<SyncDevice> },
    Accounts { accounts: Vec<SyncAccount> },
}

type Request = (SyncCommand, oneshot::Sender<Result<SyncReply>>);

#[derive(Clone)]
pub struct SyncService {
    requests: mpsc::Sender<Request>,
    status: watch::Receiver<SyncStatus>,
    foreground: watch::Sender<bool>,
}

impl SyncService {
    pub fn start(engine: &Arc<Engine>, platform: Platform) -> Self {
        let (requests, mut rx) = mpsc::channel::<Request>(16);
        let (status_tx, status) = watch::channel(SyncStatus::default());
        let (foreground, mut active) = watch::channel(platform == Platform::Desktop);
        let weak = Arc::downgrade(engine);
        let runtime = Handle::current();
        tokio::spawn(async move {
            let mut worker = Worker::new(platform, runtime);
            let mut timer = tokio::time::interval(Duration::from_secs(1));
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                let automatic = *active.borrow();
                let mut resumed = false;
                let request = tokio::select! {
                    biased;
                    result = active.changed() => {
                        if result.is_err() { break; }
                        if !*active.borrow_and_update() { continue; }
                        resumed = true;
                        None
                    },
                    request = rx.recv() => match request {
                        Some(request) => Some(request),
                        None => break,
                    },
                    _ = timer.tick(), if automatic => None,
                };
                let Some(engine) = weak.upgrade() else { break };
                let events = status_tx.clone();
                let active = active.clone();
                let task = tokio::task::spawn_blocking(move || {
                    if *active.borrow() {
                        if resumed {
                            worker.last_attempt = None;
                        }
                        worker.run(&engine, request, &events);
                    } else if let Some((_, tx)) = request {
                        let _ = tx.send(Err(anyhow!("device sync requires the foreground")));
                    }
                    worker
                });
                match task.await {
                    Ok(next) => worker = next,
                    Err(err) => {
                        status_tx.send_modify(|status| {
                            status.last_error = Some(format!("sync worker failed: {err}"));
                            status.error_kind = Some(ErrorKind::Other);
                        });
                        break;
                    }
                }
            }
        });
        Self {
            requests,
            status,
            foreground,
        }
    }

    pub(crate) fn set_foreground(&self, active: bool) {
        self.foreground.send_if_modified(|prior| {
            let changed = *prior != active;
            *prior = active;
            changed
        });
    }

    pub fn status(&self) -> SyncStatus {
        self.status.borrow().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<SyncStatus> {
        self.status.clone()
    }

    pub async fn request(&self, command: SyncCommand) -> Result<SyncReply> {
        let (tx, rx) = oneshot::channel();
        self.requests
            .send((command, tx))
            .await
            .map_err(|_| anyhow!("sync worker unavailable"))?;
        rx.await.context("sync worker unavailable")?
    }
}

#[derive(Deserialize, Serialize)]
struct Config {
    #[serde(flatten)]
    location: Location,
    group_id: String,
    device_id: String,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Location {
    Folder { folder_path: PathBuf },
    Webdav { webdav: WebDavLocation },
}

#[derive(Deserialize, Serialize)]
struct WebDavLocation {
    url: String,
    username: String,
    /// Absent in configs written before the choice existed.
    #[serde(default)]
    proxy: ProxyMode,
}

impl Location {
    fn open(&self, group: &str, password: &str) -> Result<Transport> {
        match self {
            Self::Folder { folder_path } => {
                Ok(Transport::Folder(FolderStore::open(folder_path, group)?))
            }
            Self::Webdav { webdav } => {
                Ok(Transport::Webdav(Box::new(webdav.open(group, password)?)))
            }
        }
    }
}

impl WebDavLocation {
    fn open(&self, group: &str, password: &str) -> Result<WebDavStore> {
        WebDavStore::open(&self.url, &self.username, password, group, self.proxy)
    }
}

impl SyncTarget {
    fn for_join(target: Option<Self>, payload: &mut InvitePayload) -> Result<Self> {
        match (&payload.location, target) {
            (StoreLocation::Folder, Some(target @ Self::Folder(_))) => Ok(target),
            (StoreLocation::WebDav { url, username }, target) => {
                let entered = match target {
                    Some(Self::Webdav(credentials)) => Some(credentials),
                    None => None,
                    _ => anyhow::bail!("This join code uses WebDAV"),
                };
                if let Some(password) = payload.password.take() {
                    // Only send an included password to the endpoint named by the inviter.
                    return Ok(Self::Webdav(WebDavCredentials {
                        url: url.clone(),
                        username: username.clone(),
                        password,
                        proxy: entered
                            .map(|credentials| credentials.proxy)
                            .unwrap_or_default(),
                    }));
                }
                let mut credentials = entered.context("WebDAV password is required")?;
                if credentials.url.trim().is_empty() {
                    credentials.url = url.clone();
                }
                if credentials.username.trim().is_empty() {
                    credentials.username = username.clone();
                }
                Ok(Self::Webdav(credentials))
            }
            _ => anyhow::bail!("This join code requires a sync folder"),
        }
    }

    fn connect(self, group: &str, create: bool) -> Result<(Location, Transport, Option<Secrets>)> {
        match self {
            Self::Folder(folder_path) => {
                let store = if create {
                    FolderStore::create(&folder_path, group)?
                } else {
                    FolderStore::open(&folder_path, group)?
                };
                Ok((
                    Location::Folder { folder_path },
                    Transport::Folder(store),
                    None,
                ))
            }
            Self::Webdav(WebDavCredentials {
                url,
                username,
                password,
                proxy,
            }) => {
                let webdav = WebDavLocation {
                    url: url.trim().into(),
                    username: username.trim().into(),
                    proxy,
                };
                let secret = webdav_secret(password)?;
                let store = webdav.open(group, &secret.password)?;
                store.validate(create)?;
                Ok((
                    Location::Webdav { webdav },
                    Transport::Webdav(Box::new(store)),
                    Some(secret),
                ))
            }
        }
    }
}

enum Transport {
    Folder(FolderStore),
    Webdav(Box<WebDavStore>),
}

impl Transport {
    fn begin(&mut self) -> Result<()> {
        if let Self::Webdav(store) = self {
            store.begin()?;
        }
        Ok(())
    }

    fn inventory(&self) -> Option<Vec<(String, Option<SystemTime>, u64)>> {
        match self {
            Self::Folder(store) => store.inventory().ok(),
            Self::Webdav(_) => None,
        }
    }

    fn read(&self) -> &dyn Store {
        match self {
            Self::Folder(store) => store,
            Self::Webdav(store) => store.as_ref(),
        }
    }

    fn write(&mut self) -> &mut dyn Store {
        match self {
            Self::Folder(store) => store,
            Self::Webdav(store) => store.as_mut(),
        }
    }
}

impl Store for Transport {
    fn list(&self, prefix: &str) -> Result<Vec<String>> {
        self.read().list(prefix)
    }

    fn get(&self, path: &str) -> Result<Option<Vec<u8>>> {
        self.read().get(path)
    }

    fn put(&mut self, path: &str, bytes: Vec<u8>) -> Result<()> {
        self.write().put(path, bytes)
    }

    fn delete(&mut self, path: &str) -> Result<()> {
        self.write().delete(path)
    }

    fn modified(&self, path: &str) -> Result<Option<SystemTime>> {
        self.read().modified(path)
    }
}

#[derive(Deserialize, Serialize)]
struct Session {
    group: Group,
    replay: bool,
    last_sync_ms: Option<u64>,
}

struct Local {
    config: Config,
    state: Session,
    store: Transport,
    identity: PrivateKeys,
    replica: Replica,
}

impl Local {
    fn open(engine: &Engine, config: Config) -> Result<Self> {
        let secret = {
            if engine.host.uses_keychain() {
                engine
                    .host
                    .load_keychain_secret(&secret_id(&config.device_id))?
            } else {
                engine
                    .host
                    .load_sync_secret(&engine.db.lock().unwrap(), &secret_id(&config.device_id))?
            }
        };
        ensure!(
            !secret.password.is_empty(),
            "sync device identity is unavailable"
        );
        let secret = Zeroizing::new(secret.password);
        let identity: PrivateKeys = serde_json::from_str(&secret)?;
        ensure!(
            identity.public()?.id() == config.device_id,
            "wrong sync device identity"
        );
        let raw =
            meta(&engine.db.lock().unwrap(), STATE)?.context("sync local state is unavailable")?;
        let state: Session = serde_json::from_slice(&crypto::decrypt(
            &identity.local_state,
            &state_aad(&config),
            &crypto::decode(&raw)?,
        )?)?;
        ensure!(
            state.group.id == config.group_id && state.group.device == config.device_id,
            "wrong sync local state"
        );
        let password = match &config.location {
            Location::Folder { .. } => Zeroizing::new(String::new()),
            Location::Webdav { .. } => {
                let id = webdav_secret_id(&config.device_id);
                Zeroizing::new(
                    if engine.host.uses_keychain() {
                        engine.host.load_keychain_secret(&id)?
                    } else {
                        engine
                            .host
                            .load_sync_secret(&engine.db.lock().unwrap(), &id)?
                    }
                    .password,
                )
            }
        };
        let store = config.location.open(&config.group_id, &password)?;
        Self::new(config, state, store, identity)
    }

    fn new(
        config: Config,
        state: Session,
        store: Transport,
        identity: PrivateKeys,
    ) -> Result<Self> {
        let replica = Replica::new(&state.group.device, state.group.platform)?
            .named(state.group.name.clone());
        Ok(Self {
            config,
            state,
            store,
            identity,
            replica,
        })
    }

    fn sealed_state(&self) -> Result<String> {
        let data = Zeroizing::new(serde_json::to_vec(&self.state)?);
        Ok(crypto::encode(&crypto::encrypt(
            &self.identity.local_state,
            &state_aad(&self.config),
            &data,
        )?))
    }

    fn save(&self, engine: &Engine) -> Result<()> {
        let value = self.sealed_state()?;
        set_meta(&engine.db.lock().unwrap(), STATE, &value)
    }

    fn persist_new(&self, engine: &Engine, webdav: Option<Secrets>) -> Result<()> {
        let key = secret_id(&self.config.device_id);
        let secret = Secrets {
            password: serde_json::to_string(&self.identity)?,
            ..Default::default()
        };
        let value = self.sealed_state()?;
        let config = serde_json::to_string(&self.config)?;
        let keychain = engine.host.uses_keychain();
        if keychain {
            ensure!(
                engine
                    .host
                    .replace_keychain_secret(&key, &Secrets::default(), &secret)?,
                "sync device identity already exists"
            );
        }
        let webdav_key = webdav_secret_id(&self.config.device_id);
        let mut webdav_saved = false;
        let saved = (|| {
            if keychain && let Some(secret) = &webdav {
                ensure!(
                    engine.host.replace_keychain_secret(
                        &webdav_key,
                        &Secrets::default(),
                        secret,
                    )?,
                    "could not store the WebDAV password in the keychain"
                );
                webdav_saved = true;
            }
            let conn = engine.db.lock().unwrap();
            silently(&conn, |tx| {
                tx.execute("DELETE FROM sync_devices", [])?;
                tx.execute("DELETE FROM sync_records", [])?;
                tx.execute("DELETE FROM sync_received_accounts", [])?;
                tx.execute("DELETE FROM pending_secret_writes", [])?;
                tx.execute("DELETE FROM settings WHERE key=?1", [FORWARDING_DEVICE])?;
                if !keychain {
                    engine.host.store_secret(tx, &key, &secret)?;
                    if let Some(webdav) = &webdav {
                        engine.host.store_secret(tx, &webdav_key, webdav)?;
                    }
                }
                set_meta(tx, CONFIG, &config)?;
                set_meta(tx, STATE, &value)?;
                set_meta(
                    tx,
                    ACTIVE_DEVICE,
                    if self.state.group.can_push() {
                        &self.config.device_id
                    } else {
                        ""
                    },
                )
            })
        })();
        if saved.is_err() && keychain {
            if webdav_saved && let Some(webdav) = &webdav {
                let _ =
                    engine
                        .host
                        .replace_keychain_secret(&webdav_key, webdav, &Secrets::default());
            }
            let _ = engine
                .host
                .replace_keychain_secret(&key, &secret, &Secrets::default());
        }
        saved
    }

    fn refresh(&mut self, engine: &Engine) -> Result<()> {
        self.state.replay |= self.state.group.refresh(&self.store)?;
        self.state.group.chain.settle(clock_ms());
        if self.state.group.removed() {
            set_meta(&engine.db.lock().unwrap(), ACTIVE_DEVICE, "")?;
        }
        self.state.group.load_keys(&self.store, &self.identity)?;
        // Persist the new keyring and a pending cursor reset before exchanging.
        self.save(engine)
    }

    fn sync(&mut self, engine: &Engine, runtime: &Handle, now: u64) -> Result<()> {
        self.refresh(engine)?;
        let group = &self.state.group;
        let can_push = group.can_push();
        if !can_push {
            set_meta(&engine.db.lock().unwrap(), ACTIVE_DEVICE, "")?;
        }
        ensure!(
            group.chain.tip().is_some(),
            "sync membership branches have conflicting removals"
        );
        group.check_redemption(now)?;
        ensure!(!group.removed(), "this sync device was removed");
        let choices = get_choices(&engine.db.lock().unwrap())?.choices;
        if group.waiting_for().is_some() {
            let directory = group.directory(choices.clone(), Vec::new());
            group.publish_claim(&mut self.store, &self.identity, &directory)?;
        }
        {
            let mut protected = group.protected(&self.identity, &mut self.store);
            protected.repair_own()?;
            runtime.block_on(
                engine.sync_device_pass(
                    &mut self.replica,
                    &mut protected,
                    &choices,
                    now,
                    ExchangeOptions {
                        can_push,
                        replay: self.state.replay,
                        removed: group
                            .chain
                            .tip()
                            .map(|(_, tip)| tip.removed.keys().cloned().collect())
                            .unwrap_or_default(),
                    },
                ),
            )?;
        }
        // Keep a pending replay until a pass has actually reapplied the logs.
        if self.replica.pulled() {
            self.state.replay = false;
        }
        let housekeeping_now = clock_ms();
        self.state
            .group
            .stage_invites(&mut self.store, &self.identity, housekeeping_now)?;
        self.save(engine)?;
        self.apply_intents(engine, clock_ms())?;
        self.state.group.cleanup_invites(&mut self.store)?;
        let mut protected = self.state.group.protected(&self.identity, &mut self.store);
        protected.repair_own()?;
        if self.state.group.can_push() && log::needs_compaction(&protected, &self.config.device_id)?
        {
            self.replica.compact(&mut protected)?;
        }
        ensure!(
            !self.state.group.active() || self.state.group.can_push(),
            "waiting for sync group keys"
        );
        self.state.last_sync_ms = Some(clock_ms());
        self.save(engine)
    }

    fn apply_intents(&mut self, engine: &Engine, now: u64) -> Result<()> {
        self.state.group.apply_intents(
            &mut self.store,
            &self.identity,
            |device| self.replica.accepted(&engine.db.lock().unwrap(), device),
            now,
        )?;
        self.save(engine)
    }

    fn directories(&mut self, now: u64, choices: &Choices) -> Result<Vec<SyncDeviceDirectory>> {
        self.store.begin()?;
        let group = &self.state.group;
        let (_, tip) = group.chain.tip().context("sync membership unavailable")?;
        let mut devices: BTreeMap<_, _> = tip
            .members
            .keys()
            .map(|id| {
                (
                    id.clone(),
                    SyncDeviceDirectory {
                        device: SyncDevice {
                            device_id: id.clone(),
                            name: String::new(),
                            platform: None,
                            this_device: *id == group.device,
                            last_sync_ms: None,
                            choices: None,
                            pending: false,
                        },
                        accounts: Vec::new(),
                    },
                )
            })
            .collect();
        let paths = self.store.list("devices/")?;
        for path in &paths {
            let Some((id, "device.bin")) = folder::device_path(path) else {
                continue;
            };
            let pending = !devices.contains_key(id);
            let directory = if id == group.device
                && pending
                && group.waiting_for().is_some()
                && group.check_redemption(now).is_ok()
            {
                Some(group.directory(choices.clone(), Vec::new()))
            } else if pending {
                group
                    .read_claim(&self.store, &self.identity, path)?
                    .filter(|(claim, _)| group.claim_pending(claim, now))
                    .map(|(_, directory)| directory)
            } else {
                let log = group.protected(&self.identity, &mut self.store);
                log::read_directory(&log, id)?
            };
            if let Some(DeviceDirectory {
                name,
                platform,
                choices,
                accounts,
                ..
            }) = directory
            {
                devices.insert(
                    id.into(),
                    SyncDeviceDirectory {
                        device: SyncDevice {
                            device_id: id.into(),
                            name,
                            platform: Some(platform),
                            this_device: id == group.device,
                            last_sync_ms: None,
                            choices: Some(choices),
                            pending,
                        },
                        accounts: if pending { Vec::new() } else { accounts },
                    },
                );
            }
        }
        for path in paths {
            let Some((id, name)) = folder::device_path(&path) else {
                continue;
            };
            let Some(row) = devices.get_mut(id) else {
                continue;
            };
            let time = self.store.modified(&path)?.and_then(to_ms);
            if time <= row.device.last_sync_ms {
                continue;
            }
            let authentic = if name == "device.bin" {
                row.device.choices.is_some()
            } else {
                self.state
                    .group
                    .protected(&self.identity, &mut self.store)
                    .get(&path)?
                    .is_some()
            };
            if authentic {
                row.device.last_sync_ms = time;
            }
        }
        Ok(devices.into_values().collect())
    }
}

struct SyncDeviceDirectory {
    device: SyncDevice,
    accounts: Vec<AccountDirectoryEntry>,
}

struct Worker {
    platform: Platform,
    runtime: Handle,
    loaded: bool,
    local: Option<Local>,
    status: SyncStatus,
    last_attempt: Option<Instant>,
    mark: i64,
    dirty: Option<Instant>,
    inventory: Option<Vec<(String, Option<SystemTime>, u64)>>,
}

impl Worker {
    fn new(platform: Platform, runtime: Handle) -> Self {
        Self {
            platform,
            runtime,
            loaded: false,
            local: None,
            status: SyncStatus::default(),
            last_attempt: None,
            mark: 0,
            dirty: None,
            inventory: None,
        }
    }

    fn run(
        &mut self,
        engine: &Engine,
        request: Option<Request>,
        events: &watch::Sender<SyncStatus>,
    ) {
        if let Some((command, tx)) = request {
            let reply = if matches!(command, SyncCommand::Disable) {
                self.disable(engine)
                    .map(|_| SyncReply::Status(self.status.clone()))
            } else {
                let loaded = self.load(engine);
                let report = matches!(
                    command,
                    SyncCommand::Invite { .. }
                        | SyncCommand::Devices
                        | SyncCommand::AccountsDirectory
                        | SyncCommand::RemoveDevice { .. }
                );
                if let Err(err) = &loaded {
                    self.record_error(Some(err));
                }
                let result = loaded.and_then(|()| self.command(engine, command));
                if report
                    && let Err(err) = &result
                    && ErrorKind::of(err) != ErrorKind::Other
                {
                    self.record_error(Some(err));
                }
                result
            };
            self.publish(events);
            let _ = tx.send(reply);
        } else {
            if !self.loaded
                && self
                    .last_attempt
                    .is_some_and(|last| last.elapsed() < SYNC_INTERVAL)
            {
                return;
            }
            if let Err(err) = self.load(engine).and_then(|()| self.tick(engine)) {
                if !self.loaded {
                    self.last_attempt = Some(Instant::now());
                }
                self.record_error(Some(&err));
            }
            self.publish(events);
        }
    }

    fn load(&mut self, engine: &Engine) -> Result<()> {
        if self.loaded {
            return Ok(());
        }
        let raw = meta(&engine.db.lock().unwrap(), CONFIG)?;
        if let Some(raw) = raw {
            let config: Config = serde_json::from_str(&raw)?;
            ensure!(
                self.platform != Platform::Mobile
                    || matches!(&config.location, Location::Webdav { .. }),
                "device sync on mobile requires WebDAV"
            );
            self.status.enabled = true;
            self.set_location_status(&config.location);
            self.status.group_id = Some(config.group_id.clone());
            self.status.device_id = Some(config.device_id.clone());
            let local = Local::open(engine, config)?;
            self.local = Some(local);
        }
        self.loaded = true;
        self.last_attempt = None;
        self.record_error(None);
        Ok(())
    }

    fn record_error(&mut self, error: Option<&anyhow::Error>) {
        self.status.last_error = error.map(|err| format!("{err:#}"));
        self.status.error_kind = error.map(ErrorKind::of);
    }

    fn set_location_status(&mut self, location: &Location) {
        match location {
            Location::Folder { folder_path } => {
                self.status.transport_kind = Some(TransportKind::Folder);
                self.status.folder_path = Some(folder_path.clone());
            }
            Location::Webdav { webdav } => {
                self.status.transport_kind = Some(TransportKind::Webdav);
                self.status.webdav_url = Some(webdav.url.clone());
                self.status.webdav_username = Some(webdav.username.clone());
                self.status.webdav_proxy = Some(webdav.proxy);
            }
        }
    }

    fn update_status(&mut self) {
        if let Some(local) = &self.local {
            let group = &local.state.group;
            let waiting = group
                .waiting_for()
                .filter(|_| group.check_redemption(clock_ms()).is_ok())
                .map(str::to_owned);
            self.status.enabled = true;
            self.status.group_id = Some(group.id.clone());
            self.status.device_id = Some(group.device.clone());
            self.status.device_name = Some(group.name.clone());
            self.status.last_sync_ms = local.state.last_sync_ms;
            self.status.waiting_for_confirmation = waiting.is_some();
            self.status.waiting_for = waiting;
            self.status.removed = group.removed();
        }
    }

    fn publish(&mut self, events: &watch::Sender<SyncStatus>) {
        self.update_status();
        events.send_if_modified(|prior| {
            if *prior == self.status {
                return false;
            }
            *prior = self.status.clone();
            true
        });
    }

    fn sync(&mut self, engine: &Engine) -> Result<()> {
        let local = self.local.as_mut().context("device sync is disabled")?;
        self.last_attempt = Some(Instant::now());
        self.dirty = None;
        // Save the sequence before exchanging so edits during the exchange
        // can still schedule another pass.
        self.mark = last_mark(&engine.db.lock().unwrap())?;
        self.inventory = local.store.inventory();
        let result = local
            .store
            .begin()
            .and_then(|()| local.sync(engine, &self.runtime, clock_ms()));
        self.record_error(result.as_ref().err());
        self.update_status();
        result
    }

    fn tick(&mut self, engine: &Engine) -> Result<()> {
        let Some(local) = &self.local else {
            return Ok(());
        };
        let now = Instant::now();
        let mark = last_mark(&engine.db.lock().unwrap())?;
        let inventory = local.store.inventory();
        if mark != self.mark || inventory != self.inventory {
            self.inventory = inventory;
            self.mark = mark;
            self.dirty = Some(now);
        }
        let interval = if local.state.group.has_pending_exchange(clock_ms()) {
            Some(DEBOUNCE)
        } else if self.platform == Platform::Desktop {
            Some(SYNC_INTERVAL)
        } else {
            (self.status.last_error.is_some() && !self.status.removed).then_some(RETRY_INTERVAL)
        };
        if self.last_attempt.is_none_or(|last| {
            interval.is_some_and(|interval| now.duration_since(last) >= interval)
        }) || self
            .dirty
            .is_some_and(|last| now.duration_since(last) >= DEBOUNCE)
        {
            self.sync(engine)?;
        }
        Ok(())
    }

    fn disable(&mut self, engine: &Engine) -> Result<()> {
        let keychain = engine.host.uses_keychain();
        let secret_ids = {
            let conn = engine.db.lock().unwrap();
            let config = meta(&conn, CONFIG)?
                .map(|raw| serde_json::from_str::<Config>(&raw))
                .transpose()?;
            let mut secret_ids = Vec::new();
            if let Some(config) = &config {
                secret_ids.push(secret_id(&config.device_id));
                if matches!(config.location, Location::Webdav { .. }) {
                    secret_ids.push(webdav_secret_id(&config.device_id));
                }
            }
            silently(&conn, |tx| {
                deactivate(tx)?;
                if let Some(config) = &config {
                    tx.execute("DELETE FROM settings WHERE key=?1", [FORWARDING_DEVICE])?;
                    tx.execute(
                        "DELETE FROM meta WHERE key=?1",
                        [format!("sync.checkpoint.{}", config.device_id)],
                    )?;
                }
                tx.execute("DELETE FROM meta WHERE key IN (?1,?2)", (CONFIG, STATE))?;
                tx.execute("DELETE FROM sync_devices", [])?;
                tx.execute("DELETE FROM sync_records", [])?;
                tx.execute("DELETE FROM sync_received_accounts", [])?;
                tx.execute("DELETE FROM pending_secret_writes", [])?;
                if !keychain {
                    for id in &secret_ids {
                        engine.host.delete_secret(tx, id)?;
                    }
                }
                Ok(())
            })?;
            secret_ids
        };
        *self = Self::new(self.platform, self.runtime.clone());
        self.loaded = true;
        for id in secret_ids.into_iter().filter(|_| keychain) {
            let expected = engine.host.load_keychain_secret(&id)?;
            ensure!(
                expected.is_empty()
                    || engine
                        .host
                        .replace_keychain_secret(&id, &expected, &Secrets::default())?,
                "sync device identity changed while disabling"
            );
        }
        Ok(())
    }

    fn install(
        &mut self,
        engine: &Engine,
        connection: (Location, Transport, Option<Secrets>),
        group: Group,
        identity: PrivateKeys,
    ) -> Result<SyncReply> {
        let (location, store, webdav_secret) = connection;
        let config = Config {
            location,
            group_id: group.id.clone(),
            device_id: group.device.clone(),
        };
        let state = Session {
            group,
            replay: false,
            last_sync_ms: None,
        };
        let local = Local::new(config, state, store, identity)?;
        local.persist_new(engine, webdav_secret)?;
        self.set_location_status(&local.config.location);
        self.local = Some(local);
        // Configuration succeeded. A transient exchange failure is exposed
        // through status and retried by the runner.
        let _ = self.sync(engine);
        Ok(SyncReply::Status(self.status.clone()))
    }

    fn require_supported_target(&self, target: &SyncTarget) -> Result<()> {
        ensure!(
            self.platform != Platform::Mobile || matches!(target, SyncTarget::Webdav(_)),
            "device sync on mobile requires WebDAV"
        );
        Ok(())
    }

    fn command(&mut self, engine: &Engine, command: SyncCommand) -> Result<SyncReply> {
        let now = clock_ms();
        match command {
            SyncCommand::Enable {
                target,
                device_name,
            } => {
                ensure!(self.local.is_none(), "device sync is already enabled");
                let device_name = valid_name(device_name)?;
                let identity = PrivateKeys::generate()?;
                self.require_supported_target(&target)?;
                let id = uuid::Uuid::new_v4().simple().to_string();
                let mut connection = target.connect(&id, true)?;
                let group =
                    Group::create(&mut connection.1, id, &identity, device_name, self.platform)?;
                self.install(engine, connection, group, identity)
            }
            SyncCommand::Join {
                target,
                device_name,
                mut payload,
            } => {
                ensure!(self.local.is_none(), "device sync is already enabled");
                let device_name = valid_name(device_name)?;
                let identity = PrivateKeys::generate()?;
                payload.validate()?;
                let target = SyncTarget::for_join(target, &mut payload)?;
                self.require_supported_target(&target)?;
                let connection = target.connect(&payload.group_id, false)?;
                let group = Group::join(
                    &connection.1,
                    payload,
                    &identity,
                    device_name,
                    self.platform,
                    now,
                )?;
                self.install(engine, connection, group, identity)
            }
            SyncCommand::Disable => {
                unreachable!("disable is also available before startup finishes")
            }
            SyncCommand::Invite { include_password } => {
                let local = self.local.as_mut().context("device sync is disabled")?;
                local.store.begin()?;
                local.refresh(engine)?;
                let (mut payload, grant) = local.state.group.prepare_invite(now)?;
                if let Location::Webdav { webdav } = &local.config.location {
                    payload.location = StoreLocation::WebDav {
                        url: webdav.url.clone(),
                        username: webdav.username.clone(),
                    };
                    if include_password && let Transport::Webdav(store) = &local.store {
                        // Use the active credential, including with MERON_KEYRING=off.
                        payload.password = Some(store.password().to_owned());
                    }
                }
                local.save(engine)?;
                let expires_ms = grant.expires_ms;
                local.state.group.publish_invite(
                    &mut local.store,
                    &local.identity,
                    &payload,
                    grant,
                )?;
                let join_code = payload.join_code()?;
                Ok(SyncReply::Invite(SyncInvite {
                    payload,
                    join_code,
                    expires_ms,
                }))
            }
            SyncCommand::UpdateWebDavPassword { password } => {
                let local = self.local.as_mut().context("device sync is disabled")?;
                let Location::Webdav { webdav } = &local.config.location else {
                    anyhow::bail!("device sync is not using WebDAV");
                };
                let secret = webdav_secret(password)?;
                let store = webdav.open(&local.config.group_id, &secret.password)?;
                store.validate(false)?;
                let id = webdav_secret_id(&local.config.device_id);
                if engine.host.uses_keychain() {
                    let previous = engine.host.load_keychain_secret(&id)?;
                    ensure!(
                        engine
                            .host
                            .replace_keychain_secret(&id, &previous, &secret)?,
                        "WebDAV password changed while updating"
                    );
                } else {
                    let conn = engine.db.lock().unwrap();
                    silently(&conn, |tx| engine.host.store_secret(tx, &id, &secret))?;
                }
                local.store = Transport::Webdav(Box::new(store));
                let _ = self.sync(engine);
                Ok(SyncReply::Status(self.status.clone()))
            }
            SyncCommand::SetWebDavProxy { proxy } => {
                let local = self.local.as_mut().context("device sync is disabled")?;
                let (Location::Webdav { webdav }, Transport::Webdav(store)) =
                    (&mut local.config.location, &mut local.store)
                else {
                    anyhow::bail!("device sync is not using WebDAV");
                };
                let previous = webdav.proxy;
                if previous != proxy {
                    // Build the new route first, so one that can't be used
                    // (a malformed app proxy) is never saved.
                    store.set_proxy(proxy)?;
                    webdav.proxy = proxy;
                    let saved = serde_json::to_string(&local.config)
                        .map_err(anyhow::Error::from)
                        .and_then(|config| set_meta(&engine.db.lock().unwrap(), CONFIG, &config));
                    if let Err(err) = saved {
                        if let (Location::Webdav { webdav }, Transport::Webdav(store)) =
                            (&mut local.config.location, &mut local.store)
                        {
                            webdav.proxy = previous;
                            let _ = store.set_proxy(previous);
                        }
                        return Err(err);
                    }
                    self.status.webdav_proxy = Some(proxy);
                    let _ = self.sync(engine);
                }
                Ok(SyncReply::Status(self.status.clone()))
            }
            SyncCommand::Devices => {
                let choices = get_choices(&engine.db.lock().unwrap())?.choices;
                let devices = self
                    .local
                    .as_mut()
                    .map_or_else(|| Ok(Vec::new()), |local| local.directories(now, &choices))?
                    .into_iter()
                    .map(|row| row.device)
                    .collect();
                Ok(SyncReply::Devices { devices })
            }
            SyncCommand::RemoveDevice { device_id } => {
                let local = self.local.as_mut().context("device sync is disabled")?;
                local.store.begin()?;
                local.refresh(engine)?;
                let accepted = local
                    .replica
                    .accepted(&engine.db.lock().unwrap(), &device_id)?;
                local.state.group.remove_intent(device_id, accepted)?;
                local.save(engine)?;
                local.apply_intents(engine, now)?;
                let _ = self.sync(engine);
                Ok(SyncReply::Status(self.status.clone()))
            }
            SyncCommand::GetChoices => {
                Ok(SyncReply::Choices(get_choices(&engine.db.lock().unwrap())?))
            }
            SyncCommand::SetChoices {
                choices,
                forwarding_device,
            } => {
                if let Some(Some(device)) = &forwarding_device {
                    ensure!(
                        self.local.as_ref().is_some_and(|local| local
                            .state
                            .group
                            .chain
                            .tip()
                            .is_some_and(|(_, epoch)| epoch.members.contains_key(device))),
                        "unknown forwarding device"
                    );
                }
                let conn = engine.db.lock().unwrap();
                let tx = conn.unchecked_transaction()?;
                set_meta(&tx, "sync.choices", &serde_json::to_string(&choices)?)?;
                super::store_scope(&tx, &choices.scope)?;
                if let Some(device) = forwarding_device {
                    store::setting_set(&tx, FORWARDING_DEVICE, &json!(device))?;
                }
                tx.commit()?;
                self.dirty = Some(Instant::now());
                Ok(SyncReply::Choices(get_choices(&conn)?))
            }
            SyncCommand::AccountsDirectory => {
                let mut accounts = Vec::new();
                let choices = get_choices(&engine.db.lock().unwrap())?.choices;
                if let Some(local) = &mut self.local {
                    for row in local
                        .directories(now, &choices)?
                        .into_iter()
                        .filter(|row| !row.device.this_device)
                    {
                        accounts.extend(row.accounts.into_iter().map(|account| SyncAccount {
                            device_id: row.device.device_id.clone(),
                            device_name: row.device.name.clone(),
                            account,
                        }));
                    }
                }
                Ok(SyncReply::Accounts { accounts })
            }
            SyncCommand::Now => {
                self.sync(engine)?;
                Ok(SyncReply::Status(self.status.clone()))
            }
        }
    }
}

fn valid_name(name: String) -> Result<String> {
    let name = name.trim();
    ensure!(
        !name.is_empty() && name.len() <= 256,
        "sync device name must contain 1 to 256 bytes"
    );
    Ok(name.to_owned())
}

fn get_choices(conn: &Connection) -> Result<SyncChoices> {
    let choices = meta(conn, "sync.choices")?
        .map(|raw| serde_json::from_str(&raw))
        .transpose()?
        .unwrap_or_default();
    let forwarding_device = store::settings_get(conn, &[FORWARDING_DEVICE.into()])?
        [FORWARDING_DEVICE]
        .as_str()
        .map(str::to_owned);
    Ok(SyncChoices {
        choices: current_choices(conn, &choices)?,
        forwarding_device,
    })
}

fn secret_id(device: &str) -> String {
    format!("__meron_sync_{device}__")
}

fn webdav_secret_id(device: &str) -> String {
    format!("__meron_sync_webdav_{device}__")
}

fn webdav_secret(password: String) -> Result<Secrets> {
    ensure!(!password.is_empty(), "WebDAV password is required");
    Ok(Secrets {
        password,
        ..Default::default()
    })
}

fn meta(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row("SELECT value FROM meta WHERE key=?1", [key], |row| {
            row.get(0)
        })
        .optional()?)
}

fn set_meta(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute("INSERT INTO meta(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", (key, value))?;
    Ok(())
}

fn state_aad(config: &Config) -> Vec<u8> {
    format!(
        "meron-sync/local-state/v1/{}/{}",
        config.group_id, config.device_id
    )
    .into_bytes()
}

fn to_ms(time: SystemTime) -> Option<u64> {
    time.duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis()
        .try_into()
        .ok()
}

fn clock_ms() -> u64 {
    to_ms(SystemTime::now()).unwrap_or(0)
}
