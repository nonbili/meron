use std::collections::BTreeMap;

use anyhow::Result;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Hlc;

macro_rules! kinds {
    ($($kind:ident => $name:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
        pub enum Kind {
            $(#[serde(rename = $name)] $kind),+
        }
        impl Kind {
            pub(super) fn name(self) -> &'static str {
                match self { $(Self::$kind => $name),+ }
            }
        }
    };
}

// Declaration order is also the materialization order: parents before children.
kinds! {
    Account => "account", DavAccount => "dav_account", CarddavAccount => "carddav_account",
    AccountPrefs => "account_prefs", Setting => "setting", AccountSecret => "account_secret",
    DavCalendar => "dav_calendar", CarddavBook => "carddav_book", Feed => "feed",
    Rule => "rule", RuleOrder => "rule_order", TaskList => "task_list", Task => "task",
    Event => "event", PgpPeer => "pgp_peer", PgpVerified => "pgp_verified",
    PgpAccount => "pgp_account", PgpOwn => "pgp_own",
}

/// The plaintext, version-independent record handed to the log layer.
/// The payload can contain credentials, so this type deliberately omits Debug.
#[derive(Clone, Deserialize, PartialEq, Serialize)]
pub struct Record {
    pub kind: Kind,
    pub id: String,
    pub account: Option<String>,
    pub hlc: Hlc,
    pub deleted: bool,
    pub payload: Option<Value>,
}

pub(super) type Key = (Kind, String);
pub(super) type Records = BTreeMap<Key, Record>;

impl Record {
    pub(super) fn new(kind: Kind, id: String, account: Option<String>, payload: Value) -> Self {
        Self {
            kind,
            id,
            account,
            payload: Some(payload),
            deleted: false,
            hlc: Hlc::baseline(""),
        }
    }

    pub(super) fn key(&self) -> Key {
        (self.kind, self.id.clone())
    }

    pub(super) fn value(&self) -> &Value {
        self.payload.as_ref().unwrap_or(&Value::Null)
    }

    pub(super) fn same_value(&self, other: &Self) -> bool {
        self.deleted == other.deleted
            && self.account == other.account
            && self.payload == other.payload
    }

    pub(super) fn baseline(&self) -> bool {
        self.hlc.wall_ms == 0 && self.hlc.counter == 0
    }

    pub(super) fn sensitive(&self) -> bool {
        matches!(self.kind, Kind::AccountSecret | Kind::PgpOwn)
    }

    pub(super) fn save(&self, conn: &Connection) -> Result<()> {
        // Phase 1 has no sealing key. Keep sensitive payloads in the session and
        // write only their metadata to the persistent record table.
        let payload = if self.sensitive() {
            None
        } else {
            self.payload.as_ref().map(serde_json::to_vec).transpose()?
        };
        conn.execute(
            "INSERT INTO sync_records(kind,id,account,wall_ms,counter,device_id,deleted,payload)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
             ON CONFLICT(kind,id) DO UPDATE SET account=excluded.account,wall_ms=excluded.wall_ms,
             counter=excluded.counter,device_id=excluded.device_id,deleted=excluded.deleted,payload=excluded.payload",
            params![self.kind.name(), self.id, self.account, i64::try_from(self.hlc.wall_ms)?, self.hlc.counter,
                self.hlc.device_id, self.deleted, payload],
        )?;
        Ok(())
    }
}

impl Kind {
    pub(super) fn single_use_id(self) -> bool {
        matches!(self, Kind::Task | Kind::TaskList | Kind::Event | Kind::Rule)
    }
}

pub(super) fn merge(current: Option<&Record>, incoming: &Record) -> Result<Record> {
    let Some(current) = current else {
        return Ok(incoming.clone());
    };
    // These IDs denote one object for its lifetime. A disconnected edit of
    // the old object cannot create a new one after another device removed it.
    let single_use_id = incoming.kind.single_use_id();
    let incoming_priority = (single_use_id && incoming.deleted, &incoming.hlc);
    let current_priority = (single_use_id && current.deleted, &current.hlc);
    let (winner, other) = if incoming_priority > current_priority {
        (incoming, current)
    } else {
        (current, incoming)
    };
    let mut merged = winner.clone();
    if winner.kind == Kind::PgpPeer {
        // Peer key packets form a grow-only set and only the deleted flag is
        // last-writer-wins. A tombstone keeps the packets it superseded so
        // the result is the same whatever order the versions merge in.
        merged.payload = match (&winner.payload, &other.payload) {
            (Some(left), Some(right)) if left != right => {
                use crate::openpgp::keys;
                let left = keys::parse_public(&serde_json::from_value::<Vec<u8>>(left.clone())?)?;
                let right = keys::parse_public(&serde_json::from_value::<Vec<u8>>(right.clone())?)?;
                // The process-global keyring can differ from replica to replica. The
                // existing merger retains pending designated revocations for later validation.
                let union = keys::merge_with(&left, &right, &|_| None).unwrap_or(left);
                Some(serde_json::to_value(peer_bytes(union)?)?)
            }
            (Some(value), _) | (None, Some(value)) => Some(value.clone()),
            (None, None) => None,
        };
    }
    Ok(merged)
}

// Packet order must be independent of the order in which peer segments arrived.
pub(super) fn peer_bytes(mut key: pgp::composed::SignedPublicKey) -> Result<Vec<u8>> {
    use pgp::ser::Serialize as Packet;

    fn sort<T>(
        values: &mut Vec<T>,
        bytes: impl Fn(&T) -> pgp::errors::Result<Vec<u8>>,
    ) -> Result<()> {
        let keys = values
            .iter()
            .map(bytes)
            .collect::<pgp::errors::Result<Vec<_>>>()?;
        let mut keyed: Vec<_> = keys.into_iter().zip(std::mem::take(values)).collect();
        keyed.sort_by(|a, b| a.0.cmp(&b.0));
        values.extend(keyed.into_iter().map(|(_, value)| value));
        Ok(())
    }

    sort(&mut key.details.revocation_signatures, Packet::to_bytes)?;
    sort(&mut key.details.direct_signatures, Packet::to_bytes)?;
    for user in &mut key.details.users {
        sort(&mut user.signatures, Packet::to_bytes)?;
    }
    sort(&mut key.details.users, |user| user.id.to_bytes())?;
    for attr in &mut key.details.user_attributes {
        sort(&mut attr.signatures, Packet::to_bytes)?;
    }
    sort(&mut key.details.user_attributes, |attr| {
        attr.attr.to_bytes()
    })?;
    for subkey in &mut key.public_subkeys {
        sort(&mut subkey.signatures, Packet::to_bytes)?;
    }
    sort(&mut key.public_subkeys, |subkey| subkey.key.to_bytes())?;
    crate::openpgp::keys::binary_public(&key)
}

pub(super) fn load(conn: &Connection) -> Result<Records> {
    let mut stmt = conn.prepare(
        "SELECT kind,id,account,wall_ms,counter,device_id,deleted,payload
        FROM sync_records",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get(1)?,
            r.get(2)?,
            Hlc {
                wall_ms: r.get::<_, i64>(3)? as u64,
                counter: r.get(4)?,
                device_id: r.get(5)?,
            },
            r.get(6)?,
            r.get::<_, Option<Vec<u8>>>(7)?,
        ))
    })?;
    let mut records = Records::new();
    for row in rows {
        let (kind, id, account, hlc, deleted, payload) = row?;
        let record = Record {
            kind: serde_json::from_value(Value::String(kind))?,
            id,
            account,
            hlc,
            deleted,
            payload: payload.map(|p| serde_json::from_slice(&p)).transpose()?,
        };
        records.insert(record.key(), record);
    }
    Ok(records)
}
