use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Applied, Hlc, Kind, Platform, Record, Store, apply, log, project,
    records::{Key, Records, merge},
    settings,
};
use crate::{engine::EngineHost, store};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Scope {
    pub all: bool,
    /// Natural account ids, including accounts known only to the store.
    pub accounts: BTreeSet<String>,
}

impl Default for Scope {
    fn default() -> Self {
        Self {
            all: true,
            accounts: BTreeSet::new(),
        }
    }
}

impl Scope {
    pub fn includes(&self, account: &str) -> bool {
        self.all || self.accounts.contains(account)
    }

    pub fn load(conn: &Connection) -> Result<Self> {
        Ok(Self::stored(conn)?.unwrap_or_default())
    }

    fn stored(conn: &Connection) -> Result<Option<Self>> {
        Ok(store::settings_get(conn, &["sync_scope".into()])?
            .get("sync_scope")
            .cloned()
            .map(serde_json::from_value)
            .transpose()?)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Choices {
    pub mail_accounts: bool,
    pub account_prefs: bool,
    pub passwords: bool,
    pub dav_accounts: bool,
    pub settings: bool,
    pub appearance: bool,
    pub rules: bool,
    pub rss: bool,
    pub tasks: bool,
    pub events: bool,
    pub openpgp: bool,
    pub pgp_own: bool,
    pub scope: Scope,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            mail_accounts: true,
            account_prefs: true,
            passwords: false,
            dav_accounts: true,
            settings: true,
            appearance: false,
            rules: true,
            rss: true,
            tasks: true,
            events: true,
            openpgp: true,
            pgp_own: false,
            scope: Scope::default(),
        }
    }
}

impl Choices {
    pub(super) fn allows(&self, platform: Platform, record: &Record) -> bool {
        use Kind::*;
        if record
            .account
            .as_ref()
            .is_some_and(|a| !self.scope.includes(a))
        {
            return false;
        }
        let account_kind = || {
            if record
                .account
                .as_ref()
                .is_some_and(|a| a.starts_with("rss-") && !a.contains('@'))
            {
                self.rss
            } else {
                self.mail_accounts
            }
        };
        match record.kind {
            Account => account_kind(),
            AccountPrefs => self.account_prefs && account_kind(),
            AccountSecret => {
                self.passwords
                    && match project::split(&record.id)
                        .as_ref()
                        .map(|pair| pair.0.as_str())
                    {
                        Ok("dav" | "carddav") => self.dav_accounts,
                        Ok("mail") => self.mail_accounts,
                        _ => false,
                    }
            }
            DavAccount | DavCalendar | CarddavAccount | CarddavBook => self.dav_accounts,
            Setting if record.id == "forwarding_device" => true,
            Setting => {
                self.settings
                    && settings::local_key(platform, &record.id).is_some()
                    && (settings::setting_label(&record.id) != settings::SettingLabel::Appearance
                        || self.appearance)
            }
            Rule | RuleOrder => self.rules,
            Feed => self.rss,
            TaskList | Task => self.tasks,
            Event => self.events,
            PgpPeer | PgpVerified | PgpAccount => self.openpgp,
            PgpOwn => self.openpgp && self.pgp_own,
        }
    }

    fn widens(&self, before: &Self) -> bool {
        (self.mail_accounts && !before.mail_accounts)
            || (self.account_prefs && !before.account_prefs)
            || (self.passwords && !before.passwords)
            || (self.dav_accounts && !before.dav_accounts)
            || (self.settings && !before.settings)
            || (self.appearance && !before.appearance)
            || (self.rules && !before.rules)
            || (self.rss && !before.rss)
            || (self.tasks && !before.tasks)
            || (self.events && !before.events)
            || (self.openpgp && !before.openpgp)
            || (self.pgp_own && !before.pgp_own)
            || (!before.scope.all
                && (self.scope.all || !self.scope.accounts.is_subset(&before.scope.accounts)))
    }
}

pub(super) const ACTIVE_DEVICE: &str = "sync.active_device";
pub(super) const FORWARDING_DEVICE: &str = "forwarding_device";

/// Outside device sync, rules forward as usual. Unassigned groups wait until
/// a desktop has claimed forwarding.
fn active_device(conn: &Connection) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT value FROM meta WHERE key=?1",
            [ACTIVE_DEVICE],
            |r| r.get(0),
        )
        .optional()?)
}

pub(crate) fn rule_destination_known(conn: &Connection, account: &str) -> Result<bool> {
    if active_device(conn)?.is_none() {
        return Ok(true);
    }
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM accounts WHERE id=?1 AND engine IN ('mail','local'))",
        [account],
        |r| r.get(0),
    )?)
}

pub fn can_forward(conn: &Connection) -> Result<bool> {
    let Some(active) = active_device(conn)? else {
        return Ok(true);
    };
    Ok(!active.is_empty()
        && store::settings_get(conn, &[FORWARDING_DEVICE.into()])?[FORWARDING_DEVICE].as_str()
            == Some(&active))
}

const LOCAL_REMOVALS: &str = "sync.local_removals";

fn local_removals(conn: &Connection) -> Result<BTreeSet<String>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key=?1",
            [LOCAL_REMOVALS],
            |row| row.get(0),
        )
        .optional()?;
    Ok(raw
        .map(|raw| serde_json::from_str(&raw))
        .transpose()?
        .unwrap_or_default())
}

fn save_local_removals(conn: &Connection, removed: &BTreeSet<String>) -> Result<()> {
    if removed.is_empty() {
        conn.execute("DELETE FROM meta WHERE key=?1", [LOCAL_REMOVALS])?;
    } else {
        conn.execute(
            "INSERT INTO meta(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            (LOCAL_REMOVALS, serde_json::to_string(removed)?),
        )?;
    }
    Ok(())
}

pub(super) fn mark_local_removal(conn: &Connection, id: &str) -> Result<()> {
    let mut removed = local_removals(conn)?;
    removed.insert(id.to_owned());
    save_local_removals(conn, &removed)
}

pub fn deactivate(conn: &Connection) -> Result<()> {
    conn.execute(
        "DELETE FROM meta WHERE key IN (?1,?2)",
        [ACTIVE_DEVICE, LOCAL_REMOVALS],
    )?;
    Ok(())
}

#[derive(Clone, Serialize, Deserialize)]
struct Projected {
    kind: Kind,
    id: String,
    account: Option<String>,
    /// Sensitive projections are only kept in memory.
    digest: Vec<u8>,
}

impl Projected {
    fn from(record: &Record) -> Result<Self> {
        let digest =
            ring::digest::digest(&ring::digest::SHA256, &serde_json::to_vec(&record.payload)?)
                .as_ref()
                .to_vec();
        Ok(Self {
            kind: record.kind,
            id: record.id.clone(),
            account: record.account.clone(),
            digest,
        })
    }

    fn key(&self) -> Key {
        (self.kind, self.id.clone())
    }

    fn tombstone(&self) -> Record {
        Record {
            kind: self.kind,
            id: self.id.clone(),
            account: self.account.clone(),
            hlc: Hlc::baseline(""),
            deleted: true,
            payload: None,
        }
    }
}

type Projection = BTreeMap<String, BTreeMap<Key, Projected>>;

#[derive(Clone)]
struct State {
    clock: Hlc,
    projection: Projection,
    sensitive: Projection,
    records: Records,
    outbox: Records,
    positions: BTreeMap<String, log::Position>,
    written_through: u64,
    choices: Option<Choices>,
    initialized: bool,
    rehydrate: bool,
}

#[derive(Serialize, Deserialize)]
struct Checkpoint {
    clock: Hlc,
    #[serde(default)]
    positions: Option<BTreeMap<String, log::Position>>,
    #[serde(default)]
    written_through: u64,
    choices: Option<Choices>,
    projection: BTreeMap<String, Vec<Projected>>,
    sensitive_projection: BTreeMap<String, Vec<Projected>>,
    outbox: Vec<Record>,
    // The existing host secret store supplies these payloads on restart.
    sensitive_outbox: Vec<Record>,
}

impl State {
    fn load(conn: &Connection, device: &str) -> Result<Self> {
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM meta WHERE key=?1",
                [checkpoint_key(device)],
                |r| r.get(0),
            )
            .optional()?;
        let checkpoint: Option<Checkpoint> = raw.map(|s| serde_json::from_str(&s)).transpose()?;
        let mut state = Self {
            clock: Hlc::baseline(device),
            projection: Projection::new(),
            sensitive: Projection::new(),
            records: Records::new(),
            outbox: Records::new(),
            positions: BTreeMap::new(),
            written_through: 0,
            choices: None,
            initialized: checkpoint.is_some(),
            rehydrate: checkpoint.is_some(),
        };
        if let Some(checkpoint) = checkpoint {
            state.clock = checkpoint.clock;
            state.choices = checkpoint.choices;
            state.written_through = checkpoint.written_through;
            state.positions = if let Some(positions) = checkpoint.positions {
                positions
            } else {
                let mut positions = conn.prepare("SELECT id,last_segment FROM sync_devices")?;
                positions
                    .query_map([], |row| {
                        let mut position = log::Position::default();
                        position.through = row.get::<_, i64>(1)? as u64;
                        Ok((row.get(0)?, position))
                    })?
                    .collect::<rusqlite::Result<_>>()?
            };
            state.projection = restore_projection(checkpoint.projection);
            state.sensitive = restore_projection(checkpoint.sensitive_projection);
            // Drop sources that no longer sync, such as proxy passwords.
            state
                .sensitive
                .retain(|source, _| SENSITIVE.contains(&source.as_str()));
            state.outbox = checkpoint
                .outbox
                .into_iter()
                .chain(checkpoint.sensitive_outbox)
                .filter(|r| !project::retired(r))
                .map(|r| project::without_retired_fields(&r).unwrap_or(r))
                .map(|r| (r.key(), r))
                .collect();
            state.records = super::records::load(conn)?;
        }
        Ok(state)
    }

    fn save(&self, conn: &Connection) -> Result<()> {
        let checkpoint = Checkpoint {
            clock: self.clock.clone(),
            positions: Some(self.positions.clone()),
            written_through: self.written_through,
            choices: self.choices.clone(),
            projection: self
                .projection
                .iter()
                .map(|(source, entries)| (source.clone(), entries.values().cloned().collect()))
                .collect(),
            sensitive_projection: self
                .sensitive
                .iter()
                .map(|(source, entries)| {
                    let metadata = entries
                        .values()
                        .cloned()
                        .map(|mut projected| {
                            projected.digest.clear();
                            projected
                        })
                        .collect();
                    (source.clone(), metadata)
                })
                .collect(),
            outbox: self
                .outbox
                .values()
                .filter(|record| !record.sensitive())
                .cloned()
                .collect(),
            sensitive_outbox: self
                .outbox
                .values()
                .filter(|record| record.sensitive())
                .map(|record| {
                    let mut metadata = record.clone();
                    metadata.payload = None;
                    metadata
                })
                .collect(),
        };
        conn.execute("INSERT INTO meta(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            (checkpoint_key(&self.clock.device_id), serde_json::to_string(&checkpoint)?))?;
        Ok(())
    }

    fn stage(
        &mut self,
        conn: &Connection,
        mut record: Record,
        baseline: bool,
        now: u64,
    ) -> Result<()> {
        let key = record.key();
        // A record received or sent before proxies became device-local
        // differs only by the proxy, which is not an edit to publish.
        if self.records.get(&key).is_some_and(|old| {
            old.same_value(&record)
                || project::without_retired_fields(old).is_some_and(|old| old.same_value(&record))
        }) {
            return Ok(());
        }
        if record.kind.single_use_id()
            && !record.deleted
            && self.records.get(&key).is_some_and(|old| old.deleted)
        {
            return Ok(());
        }
        record.hlc = if baseline {
            if self.records.contains_key(&key) {
                return Ok(());
            }
            Hlc::baseline(&self.clock.device_id)
        } else {
            self.clock.tick(now);
            self.clock.clone()
        };
        if record.kind == Kind::AccountSecret {
            conn.execute(
                "DELETE FROM pending_secret_writes WHERE kind='account_secret' AND row_key=?1",
                [&record.id],
            )?;
        }
        self.accept(conn, record.clone())?;
        self.outbox.insert(key, record);
        Ok(())
    }

    fn accept(&mut self, conn: &Connection, record: Record) -> Result<()> {
        record.save(conn)?;
        self.records.insert(record.key(), record);
        Ok(())
    }
}

fn restore_projection(sources: BTreeMap<String, Vec<Projected>>) -> Projection {
    sources
        .into_iter()
        .map(|(source, entries)| (source, entries.into_iter().map(|p| (p.key(), p)).collect()))
        .collect()
}

fn checkpoint_key(device: &str) -> String {
    format!("sync.checkpoint.{device}")
}

#[derive(Clone)]
struct Mark {
    seq: i64,
    source: String,
    row: String,
    deleted: bool,
}

fn marks(conn: &Connection) -> Result<Vec<Mark>> {
    let mut stmt =
        conn.prepare("SELECT seq,source,row_key,deleted FROM sync_changes ORDER BY seq")?;
    let rows = stmt.query_map([], |r| {
        Ok(Mark {
            seq: r.get(0)?,
            source: r.get(1)?,
            row: r.get(2)?,
            deleted: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(super) fn last_mark(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name='sync_changes'),0)",
        [],
        |r| r.get(0),
    )?)
}

const SENSITIVE: &[&str] = &["account_secrets", "openpgp_own_keys"];

fn projection(sources: &project::Sources) -> Result<Projection> {
    sources
        .iter()
        .map(|(source, records)| {
            let records = records
                .values()
                .map(|r| Ok((r.key(), Projected::from(r)?)))
                .collect::<Result<_>>()?;
            Ok((source.clone(), records))
        })
        .collect()
}

fn secret_mark(
    conn: &Connection,
    ids: &project::Identities,
    mark: &Mark,
    state: &State,
) -> Result<Option<Record>> {
    let secret = |target: &str, id: &str, account: Option<String>| {
        Record::new(
            Kind::AccountSecret,
            project::pair(target, id),
            account,
            Value::Null,
        )
    };
    Ok(match mark.source.as_str() {
        "account_secrets" => {
            if let Some(id) = ids.natural(&mark.row) {
                if store::load_account(conn, &mark.row)?.is_some_and(|c| c.auth_type == "password")
                {
                    Some(secret("mail", id, Some(id.into())))
                } else {
                    None
                }
            } else {
                [("dav", false), ("carddav", true)]
                    .into_iter()
                    .find_map(|(kind, card)| {
                        ids.dav_natural(&mark.row, card)
                            .map(|id| secret(kind, id, None))
                    })
            }
        }
        "openpgp_own_keys" => {
            let local: Option<String> = conn
                .query_row(
                    "SELECT account_id FROM openpgp_own_keys WHERE fingerprint=?1",
                    [&mark.row],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(account) = local.as_deref().and_then(|local| ids.natural(local)) {
                Some(Record::new(
                    Kind::PgpOwn,
                    mark.row.clone(),
                    Some(account.into()),
                    Value::Null,
                ))
            } else {
                state
                    .records
                    .get(&(Kind::PgpOwn, mark.row.clone()))
                    .cloned()
            }
        }
        _ => None,
    })
}

fn capture(
    conn: &Connection,
    host: &dyn EngineHost,
    keychain: &project::KeychainSecrets,
    state: &mut State,
    platform: Platform,
    choices: &Choices,
    now: u64,
) -> Result<()> {
    let marks = marks(conn)?;
    let mut removed = local_removals(conn)?;
    if !removed.is_empty() {
        // An account can be set up locally again while it is out of scope.
        let ids = project::Identities::load(conn)?;
        let count = removed.len();
        removed.retain(|id| ids.local(id).is_none());
        if removed.len() != count {
            save_local_removals(conn, &removed)?;
        }
        // Projection diffs can run for another account's edit even though
        // this deletion was deliberately performed without capture triggers.
        for projection in [&mut state.projection, &mut state.sensitive] {
            for entries in projection.values_mut() {
                entries
                    .retain(|_, row| row.account.as_ref().is_none_or(|id| !removed.contains(id)));
            }
        }
    }
    let first = !state.initialized;
    let ordinary_dirty: BTreeSet<_> = marks
        .iter()
        .filter(|m| !SENSITIVE.contains(&m.source.as_str()))
        .map(|m| m.source.as_str())
        .collect();
    if first || !ordinary_dirty.is_empty() {
        let local = project::ordinary(conn, platform)?;
        let projected = projection(&local)?;
        let identity_changed = ordinary_dirty
            .iter()
            .any(|source| matches!(*source, "accounts" | "dav_accounts" | "carddav_accounts"));
        for source in local
            .keys()
            .chain(state.projection.keys())
            .cloned()
            .collect::<BTreeSet<_>>()
        {
            if !first && !identity_changed && !ordinary_dirty.contains(source.as_str()) {
                continue;
            }
            if let Some(candidates) = local.get(&source) {
                for (key, candidate) in candidates {
                    let current = &projected[&source][key];
                    if !state
                        .projection
                        .get(&source)
                        .and_then(|old| old.get(key))
                        .is_some_and(|old| {
                            old.account == current.account && old.digest == current.digest
                        })
                    {
                        state.stage(conn, candidate.clone(), first, now)?;
                    }
                }
            }
            if !first && let Some(previous) = state.projection.get(&source) {
                let removed: Vec<_> = previous
                    .iter()
                    .filter(|(key, old)| {
                        !projected
                            .get(&source)
                            .is_some_and(|new| new.contains_key(*key))
                            // A setting that became device-local is not deleted
                            // on the other devices.
                            && !(old.kind == Kind::Setting
                                && settings::local_key(platform, &old.id).is_none())
                    })
                    .map(|(_, old)| old.tombstone())
                    .collect();
                for old in removed {
                    state.stage(conn, old, false, now)?;
                }
            }
        }
        state.projection = projected;
    }

    // Pre-sync writes describe the baseline, including sensitive slices that
    // have not been enabled. Do not later misinterpret those as recent edits.
    let mut consumed: Vec<_> = marks
        .iter()
        .filter(|m| first || !SENSITIVE.contains(&m.source.as_str()))
        .map(|m| m.seq)
        .collect();
    let widen = state.rehydrate
        || state
            .choices
            .as_ref()
            .is_none_or(|previous| choices.widens(previous));
    if (choices.passwords || (choices.openpgp && choices.pgp_own))
        && (widen || !ordinary_dirty.is_empty() || consumed.len() != marks.len())
    {
        let ids = project::Identities::load(conn)?;
        let local = project::sensitive(conn, host, keychain, choices)?;
        let mut changes = BTreeMap::new();
        for mark in marks
            .iter()
            .filter(|m| !first && SENSITIVE.contains(&m.source.as_str()))
        {
            if let Some(record) = secret_mark(conn, &ids, mark, state)? {
                if !choices.allows(platform, &record) {
                    continue;
                }
                changes.insert(record.key(), (record, mark.deleted));
                consumed.push(mark.seq);
            } else if mark.source != "openpgp_own_keys" || !mark.deleted {
                // If a parent was deleted, the prior sensitive projection still
                // identifies its record when the slice is next enabled.
                consumed.push(mark.seq);
            }
        }
        let projected = projection(&local)?;
        let pending: BTreeSet<String> = {
            let mut stmt = conn
                .prepare("SELECT row_key FROM pending_secret_writes WHERE kind='account_secret'")?;
            stmt.query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        for (source, records) in &local {
            for (key, record) in records {
                let current = &projected[source][key];
                if let Some(staged) = state.outbox.get(key)
                    && !staged.deleted
                    && staged.payload.is_none()
                    && !changes.contains_key(key)
                {
                    let mut record = record.clone();
                    record.hlc = staged.hlc.clone();
                    state.accept(conn, record.clone())?;
                    state.outbox.insert(key.clone(), record);
                } else if (changes.contains_key(key) || !pending.contains(&record.id))
                    && !state
                        .sensitive
                        .get(source)
                        .and_then(|old| old.get(key))
                        .is_some_and(|old| {
                            old.digest == current.digest && old.account == current.account
                        })
                {
                    state.stage(
                        conn,
                        record.clone(),
                        first || !changes.contains_key(key),
                        now,
                    )?;
                }
            }
        }
        for (key, (mut record, deleted)) in changes {
            if !first && deleted && !local.values().any(|rows| rows.contains_key(&key)) {
                record.deleted = true;
                record.payload = None;
                state.stage(conn, record, first, now)?;
            }
        }
        for (source, previous) in state.sensitive.clone() {
            let removed: Vec<_> = previous
                .values()
                .filter(|old| {
                    let tomb = old.tombstone();
                    choices.allows(platform, &tomb)
                        && !pending.contains(&tomb.id)
                        && !local
                            .get(&source)
                            .is_some_and(|new| new.contains_key(&tomb.key()))
                })
                .map(Projected::tombstone)
                .collect();
            // Include deletions of a parent whose secret row identifier is no longer available.
            for tomb in removed {
                if !state.records.get(&tomb.key()).is_some_and(|r| r.deleted) {
                    state.stage(conn, tomb, first, now)?;
                }
            }
        }
        for source in SENSITIVE {
            let previous = state.sensitive.entry((*source).into()).or_default();
            previous.retain(|_, p| !choices.allows(platform, &p.tombstone()));
            if let Some(projected) = projected.get(*source) {
                previous.extend(projected.clone());
            }
        }
    }
    for seq in consumed {
        conn.execute("DELETE FROM sync_changes WHERE seq=?1", [seq])?;
    }
    state.initialized = true;
    state.save(conn)?;
    Ok(())
}

struct CaptureSnapshot {
    seen: i64,
    choices: Choices,
    keychain: project::KeychainSecrets,
}

pub(super) fn current_choices(conn: &Connection, choices: &Choices) -> Result<Choices> {
    let mut configured = choices.clone();
    if let Some(scope) = Scope::stored(conn)? {
        configured.scope = scope;
    }
    Ok(configured)
}

// A mark may arrive while the host reads the keychain. Validate the snapshot
// under a write transaction before using it to consume any marks.
fn capture_transaction<T>(
    db: &Mutex<Connection>,
    host: &dyn EngineHost,
    choices: &Choices,
    previous: Option<&CaptureSnapshot>,
    scan_clean: impl Fn(&Choices) -> bool,
    write: impl FnOnce(&Connection, &CaptureSnapshot) -> Result<T>,
) -> Result<(T, CaptureSnapshot)> {
    loop {
        let (configured, seen, targets) = {
            let conn = db.lock().unwrap();
            let configured = current_choices(&conn, choices)?;
            let seen = last_mark(&conn)?;
            let targets = if host.uses_keychain()
                && !previous.is_some_and(|p| p.seen == seen && p.choices == configured)
                && (scan_clean(&configured)
                    || conn.query_row("SELECT EXISTS(SELECT 1 FROM sync_changes)", [], |row| {
                        row.get(0)
                    })?) {
                project::password_targets(&conn, &configured)?
            } else {
                Vec::new()
            };
            (configured, seen, targets)
        };
        let keychain = if let Some(previous) = previous
            && previous.seen == seen
            && previous.choices == configured
        {
            previous.keychain.clone()
        } else {
            targets
                .into_iter()
                .map(|target| {
                    let secret = host.load_keychain_secret(&target.local)?;
                    Ok((target.local, secret))
                })
                .collect::<Result<_>>()?
        };
        let conn = db.lock().unwrap();
        let tx =
            rusqlite::Transaction::new_unchecked(&conn, rusqlite::TransactionBehavior::Immediate)?;
        if last_mark(&tx)? != seen || current_choices(&tx, choices)? != configured {
            continue;
        }
        let snapshot = CaptureSnapshot {
            seen,
            choices: configured,
            keychain,
        };
        let result = write(&tx, &snapshot)?;
        tx.commit()?;
        return Ok((result, snapshot));
    }
}

// Own-key deletion marks predate natural IDs and contain just the fingerprint.
// A key removed while the category was off can get its owner from the pull.
fn reconcile_own_key_removals(
    conn: &Connection,
    state: &mut State,
    remote: &Records,
    now: u64,
) -> Result<()> {
    let pending: BTreeMap<_, _> = marks(conn)?
        .into_iter()
        .filter(|mark| mark.source == "openpgp_own_keys")
        .map(|mark| (mark.row.clone(), mark))
        .collect();
    for (fingerprint, mark) in pending {
        let key = (Kind::PgpOwn, fingerprint);
        let Some(incoming) = remote.get(&key) else {
            continue;
        };
        if !mark.deleted || incoming.deleted || state.records.contains_key(&key) {
            continue;
        }
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM openpgp_own_keys WHERE fingerprint=?1)",
            [&incoming.id],
            |row| row.get(0),
        )?;
        if !exists {
            let mut removed = incoming.clone();
            removed.deleted = true;
            removed.payload = None;
            state.stage(conn, removed, false, now)?;
            conn.execute(
                "DELETE FROM sync_changes WHERE source='openpgp_own_keys' AND row_key=?1",
                [&incoming.id],
            )?;
        }
    }
    Ok(())
}

/// A single device's sync session. Keep one instance per device/store pair.
/// The caller serializes exchanges and owns store membership and scheduling.
#[derive(Default)]
pub(super) struct ExchangeOptions {
    pub can_push: bool,
    pub replay: bool,
    /// Devices the membership chain removed. A forwarder among them can no
    /// longer forward, so another device takes over.
    pub removed: BTreeSet<String>,
}

pub struct Replica {
    device: String,
    name: String,
    platform: Platform,
    state: Option<State>,
    applied: Applied,
    /// Whether the last exchange committed what it pulled. A pass that bails
    /// out because the scope changed mid-pull leaves cursors untouched.
    pulled: bool,
}

impl Replica {
    pub fn new(device: impl Into<String>, platform: Platform) -> Result<Self> {
        let device = device.into();
        ensure!(
            !device.is_empty()
                && device
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
            "invalid sync device id"
        );
        Ok(Self {
            device,
            name: String::new(),
            platform,
            state: None,
            applied: Applied::default(),
            pulled: false,
        })
    }

    pub fn device_id(&self) -> &str {
        &self.device
    }

    pub(super) fn named(mut self, name: String) -> Self {
        self.name = name;
        self
    }

    pub(super) fn accepted(
        &self,
        conn: &Connection,
        device: &str,
    ) -> Result<super::membership::Removal> {
        let loaded;
        let state = match &self.state {
            Some(state) => state,
            None => {
                loaded = State::load(conn, &self.device)?;
                &loaded
            }
        };
        Ok(state
            .positions
            .get(device)
            .map_or_else(Default::default, log::Position::accepted))
    }

    #[cfg(test)]
    pub fn sync(
        &mut self,
        db: &Mutex<Connection>,
        host: &dyn EngineHost,
        store: &mut impl Store,
        choices: &Choices,
        now_ms: u64,
    ) -> Result<Applied> {
        self.sync_pass(
            db,
            host,
            store,
            choices,
            now_ms,
            ExchangeOptions {
                can_push: true,
                ..Default::default()
            },
        )
    }

    pub(super) fn sync_pass(
        &mut self,
        db: &Mutex<Connection>,
        host: &dyn EngineHost,
        store: &mut impl Store,
        choices: &Choices,
        now_ms: u64,
        options: ExchangeOptions,
    ) -> Result<Applied> {
        self.exchange(db, host, store, choices, now_ms, options)?;
        Ok(self.take_applied())
    }

    pub(super) fn retain_applied(&mut self, applied: Applied) {
        self.applied.extend(applied);
    }

    pub(super) fn pulled(&self) -> bool {
        self.pulled
    }

    pub fn take_applied(&mut self) -> Applied {
        std::mem::take(&mut self.applied)
    }

    fn exchange(
        &mut self,
        db: &Mutex<Connection>,
        host: &dyn EngineHost,
        store: &mut impl Store,
        choices: &Choices,
        now: u64,
        options: ExchangeOptions,
    ) -> Result<()> {
        self.pulled = false;
        let mut next = match &self.state {
            Some(state) => state.clone(),
            None => State::load(&db.lock().unwrap(), &self.device)?,
        };
        let platform = self.platform;
        let previous_choices = next.choices.clone();
        let rehydrate = next.rehydrate;
        let (_, captured) = capture_transaction(
            db,
            host,
            choices,
            None,
            |configured| {
                rehydrate
                    || previous_choices
                        .as_ref()
                        .is_none_or(|before| configured.widens(before))
            },
            |tx, snapshot| {
                capture(
                    tx,
                    host,
                    &snapshot.keychain,
                    &mut next,
                    platform,
                    &snapshot.choices,
                    now,
                )?;
                tx.execute("INSERT INTO meta(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                (ACTIVE_DEVICE, if options.can_push { self.device.as_str() } else { "" }))?;
                Ok(())
            },
        )?;
        self.state = Some(next.clone());
        let configured = &captured.choices;
        let mut restoring = local_removals(&db.lock().unwrap())?;
        restoring.retain(|id| {
            configured.allows(
                platform,
                &Record::new(Kind::Account, id.clone(), Some(id.clone()), Value::Null),
            )
        });

        let previous = next.choices.clone();
        if options.replay {
            next.positions.clear();
        }
        let mut incoming = log::read(store, &mut next.positions)?;
        let widening = previous
            .as_ref()
            .is_some_and(|before| configured.widens(before));
        if widening || next.rehydrate || !restoring.is_empty() {
            let mut replay_positions = BTreeMap::new();
            let replay = log::read(store, &mut replay_positions)?;
            for (device, replay_position) in replay_positions {
                next.positions
                    .entry(device)
                    .or_default()
                    .remember_replay(replay_position);
            }
            incoming.extend(replay.into_iter().filter(|record| {
                configured.allows(platform, record)
                    && ((next.rehydrate && record.sensitive())
                        || record
                            .account
                            .as_ref()
                            .is_some_and(|id| restoring.contains(id))
                        || previous
                            .as_ref()
                            .is_none_or(|before| !before.allows(platform, record)))
            }));
        }
        let mut remote = Records::new();
        for record in incoming {
            if record.hlc.device_id != self.device && record.hlc >= next.clock {
                next.clock.receive(now, &record.hlc);
            }
            if configured.allows(platform, &record) {
                remote.insert(record.key(), merge(remote.get(&record.key()), &record)?);
            }
        }

        let forwarding = (Kind::Setting, FORWARDING_DEVICE.into());
        let mut mobile_forwarders = BTreeSet::new();
        if platform == Platform::Desktop {
            for record in [next.records.get(&forwarding), remote.get(&forwarding)]
                .into_iter()
                .flatten()
            {
                if record.baseline()
                    && let Some(device) = record.value().as_str()
                    && device != self.device
                    && !mobile_forwarders.contains(device)
                    && log::read_directory(store, device)?
                        .is_some_and(|d| d.platform == Platform::Mobile)
                {
                    mobile_forwarders.insert(device.to_owned());
                }
            }
        }

        // Capture edits made during the pull before merging it. A new scope
        // needs a fresh pull, so leave the cursors and incoming data untouched.
        let (changed, applied_capture) = capture_transaction(
            db,
            host,
            choices,
            Some(&captured),
            |_| false,
            |tx, snapshot| {
                let choices = &snapshot.choices;
                if choices != configured {
                    return Ok(None);
                }
                if snapshot.seen > captured.seen {
                    capture(
                        tx,
                        host,
                        &snapshot.keychain,
                        &mut next,
                        platform,
                        choices,
                        now,
                    )?;
                }
                tx.execute("UPDATE sync_state SET applying=1", [])?;
                if choices.pgp_own && choices.openpgp {
                    reconcile_own_key_removals(tx, &mut next, &remote, now)?;
                }
                let mut changed = BTreeSet::new();
                for (key, record) in remote {
                    let local = next.records.get(&key);
                    let unpublished_baseline = next.outbox.get(&key).is_some_and(Record::baseline)
                        && record.hlc.device_id != self.device;
                    let missing_payload = local.is_some_and(|old| {
                        !old.deleted && old.payload.is_none() && old.hlc == record.hlc
                    });
                    let merged = if unpublished_baseline || missing_payload {
                        record
                    } else {
                        merge(local, &record)?
                    };
                    if let Some(staged) = next.outbox.get(&key) {
                        if unpublished_baseline
                            || (merged.deleted && !staged.deleted)
                            || (merged.hlc > staged.hlc
                                && (key.0 != Kind::PgpPeer || merged.deleted))
                        {
                            next.outbox.remove(&key);
                        }
                    }
                    let restore_account = key.0 == Kind::Account && restoring.contains(&key.1);
                    if restore_account
                        || local.is_none_or(|old| !old.same_value(&merged))
                        || unpublished_baseline
                    {
                        changed.insert(key);
                    }
                    if local != Some(&merged) {
                        next.accept(tx, merged)?;
                    }
                }
                for key in next.projection.values().flat_map(|source| source.keys()) {
                    if key.0.single_use_id()
                        && next.records.get(key).is_some_and(|record| {
                            record.deleted && choices.allows(platform, record)
                        })
                    {
                        changed.insert(key.clone());
                    }
                }
                let current = next.records.get(&forwarding);
                // A desktop supersedes the automatic mobile choice. Explicit
                // forwarding-device settings remain normal LWW user edits.
                let take_over = platform == Platform::Desktop
                    && current.is_some_and(|record| {
                        record.baseline()
                            && record
                                .value()
                                .as_str()
                                .is_some_and(|device| mobile_forwarders.contains(device))
                    });
                let orphaned = current.is_some_and(|record| {
                    !record.deleted
                        && record
                            .value()
                            .as_str()
                            .is_some_and(|device| options.removed.contains(device))
                });
                let elect = options.can_push && (current.is_none() || take_over || orphaned);
                if elect {
                    next.stage(
                        tx,
                        Record::new(
                            Kind::Setting,
                            forwarding.1,
                            None,
                            Value::String(self.device.clone()),
                        ),
                        !take_over && !orphaned,
                        now,
                    )?;
                    changed.insert((Kind::Setting, FORWARDING_DEVICE.into()));
                }
                let applied = apply::materialize(tx, &next.records, &changed, choices, platform)?;
                if !restoring.is_empty() {
                    let mut removed = local_removals(tx)?;
                    removed.retain(|id| !restoring.contains(id));
                    save_local_removals(tx, &removed)?;
                }
                if elect || !applied.is_empty() {
                    let local = project::ordinary(tx, platform)?;
                    // What was unsent in a calendar removed just now is kept on
                    // this device, which the others have yet to hear of.
                    for source in ["task_lists", "tasks", "events"] {
                        for (key, kept) in local.get(source).into_iter().flatten() {
                            if !next.records.contains_key(key) {
                                next.stage(tx, kept.clone(), false, now)?;
                            }
                        }
                    }
                    next.projection = projection(&local)?;
                }
                next.choices = Some(choices.clone());
                next.rehydrate = false;
                if options.replay {
                    tx.execute("DELETE FROM sync_devices", [])?;
                }
                for (origin, position) in &next.positions {
                    tx.execute(
                        "INSERT INTO sync_devices(id,last_segment) VALUES(?1,?2)
                     ON CONFLICT(id) DO UPDATE SET last_segment=excluded.last_segment",
                        (origin, i64::try_from(position.through)?),
                    )?;
                }
                next.save(tx)?;
                tx.execute("UPDATE sync_state SET applying=0", [])?;
                Ok(Some(applied))
            },
        )?;
        let Some(changed) = changed else {
            return Ok(());
        };
        self.pulled = true;
        self.applied.extend(changed);
        self.state = Some(next.clone());

        let secret_result = apply::drain_secrets(
            db,
            host,
            &next.records,
            configured,
            platform,
            &applied_capture.keychain,
            applied_capture.seen,
            &mut self.applied,
        );
        // Successful writes update the sensitive projection without sweeping or
        // re-reading the host's secrets. Failed markers stay queued for retry.
        self.update_secret_projection(&db.lock().unwrap(), &mut next, configured)?;
        self.state = Some(next.clone());
        secret_result?;
        if !options.can_push {
            return Ok(());
        }

        let accounts = {
            let conn = db.lock().unwrap();
            if current_choices(&conn, choices)? != *configured {
                return Ok(());
            }
            project::directory(&conn)?
        };
        let outgoing: Vec<_> = next
            .outbox
            .values()
            .filter(|r| configured.allows(platform, r) && (r.deleted || r.payload.is_some()))
            .cloned()
            .collect();
        if let Some(number) =
            log::write(store, &self.device, next.written_through, outgoing.clone())?
        {
            next.written_through = number;
        }
        for record in outgoing {
            next.outbox.remove(&record.key());
        }
        next.save(&db.lock().unwrap())?;
        self.state = Some(next);
        log::write_directory(
            store,
            &super::DeviceDirectory {
                device_id: self.device.clone(),
                name: self.name.clone(),
                platform,
                choices: configured.clone(),
                accounts,
            },
        )?;
        Ok(())
    }

    fn update_secret_projection(
        &self,
        conn: &Connection,
        state: &mut State,
        choices: &Choices,
    ) -> Result<()> {
        for record in state
            .records
            .values()
            .filter(|r| r.kind == Kind::AccountSecret && choices.allows(self.platform, r))
        {
            let queued: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM pending_secret_writes WHERE kind='account_secret' AND row_key=?1)",
                [&record.id], |r| r.get(0))?;
            if queued || (!record.deleted && record.payload.is_none()) {
                continue;
            }
            let projections = state.sensitive.entry("account_secrets".into()).or_default();
            if record.deleted {
                projections.remove(&record.key());
            } else {
                projections.insert(record.key(), Projected::from(record)?);
            }
        }
        // Own keys are written in the apply transaction.
        let own = state
            .sensitive
            .entry("openpgp_own_keys".into())
            .or_default();
        for record in state
            .records
            .values()
            .filter(|r| r.kind == Kind::PgpOwn && choices.allows(self.platform, r))
        {
            if record.deleted {
                own.remove(&record.key());
            } else if record.payload.is_some()
                && conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM openpgp_own_keys WHERE fingerprint=?1)",
                    [&record.id],
                    |row| row.get::<_, bool>(0),
                )?
            {
                own.insert(record.key(), Projected::from(record)?);
            }
        }
        Ok(())
    }

    pub(super) fn compact(&self, store: &mut impl Store) -> Result<()> {
        log::compact(store, &self.device)
    }
}
