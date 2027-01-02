use std::collections::BTreeSet;

use anyhow::{Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, params, params_from_iter, types::Value as SqlValue};
use serde::Serialize;
use serde_json::{Value, json};

use super::{
    Choices, Kind, Platform, Record,
    project::{self, Identities, split, string},
    records::{Key, Records},
    settings,
};
use crate::{engine::EngineHost, store};

/// Local identifiers for the runtime to invalidate after the transaction.
#[derive(Clone, Default, Serialize)]
pub struct Applied {
    pub kinds: BTreeSet<Kind>,
    pub accounts: BTreeSet<String>,
    pub dav_accounts: BTreeSet<String>,
    pub carddav_accounts: BTreeSet<String>,
    pub feeds_refetched: BTreeSet<String>,
}

impl Applied {
    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty()
    }
}

fn json_column(conn: &Connection, table: &str, column: &str, id: &str) -> Result<Value> {
    let raw: Option<String> = conn
        .query_row(
            &format!("SELECT {column} FROM {table} WHERE id=?1"),
            [id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!({})))
}

fn set_fields(old: &mut Value, new: &Value, fields: &[&str]) {
    if !old.is_object() {
        *old = json!({});
    }
    let old = old.as_object_mut().unwrap();
    for &field in fields {
        old.remove(field);
        if let Some(value) = new.get(field) {
            old.insert(field.into(), value.clone());
        }
    }
}

fn sql_value(value: &Value, column: &str) -> Result<SqlValue> {
    Ok(match (column, value) {
        ("config" | "prefs" | "json", _) => SqlValue::Text(value.to_string()),
        ("secret_key", _) => SqlValue::Blob(serde_json::from_value(value.clone())?),
        (_, Value::Null) => SqlValue::Null,
        (_, Value::String(s)) => SqlValue::Text(s.clone()),
        (_, Value::Bool(b)) => SqlValue::Integer(i64::from(*b)),
        (_, Value::Number(n)) if n.is_i64() => SqlValue::Integer(n.as_i64().unwrap()),
        _ => bail!("invalid sync column value for {column}"),
    })
}

fn upsert(
    conn: &Connection,
    table: &str,
    pk: &str,
    id: &str,
    columns: &[&str],
    p: &Value,
) -> Result<()> {
    let mut values = vec![SqlValue::Text(id.into())];
    for &column in columns {
        values.push(sql_value(&p[column], column)?);
    }
    let binds = vec!["?"; values.len()].join(",");
    let updates = columns
        .iter()
        .map(|column| format!("{column}=excluded.{column}"))
        .collect::<Vec<_>>()
        .join(",");
    conn.execute(&format!(
        "INSERT INTO {table}({pk},{}) VALUES ({binds}) ON CONFLICT({pk}) DO UPDATE SET {updates}",
        columns.join(","),
    ), params_from_iter(values))?;
    Ok(())
}

fn delete(conn: &Connection, table: &str, id: &str) -> Result<()> {
    conn.execute(&format!("DELETE FROM {table} WHERE id=?1"), [id])?;
    Ok(())
}

fn account(
    conn: &Connection,
    record: &Record,
    ids: &Identities,
    changes: &mut Applied,
) -> Result<()> {
    let local = ids.local(&record.id);
    if record.deleted {
        if let Some(local) = local {
            if store::load_account(conn, local)?.is_some() {
                queue_account_removal(conn, "remove_mail", local)?;
            }
            // Its aliases' SMTP passwords are this device's alone, and their
            // keys can only be found while the aliases still exist.
            for key in store::alias_smtp_secret_keys(conn, local) {
                queue_account_removal(conn, REMOVE_ALIAS_SMTP, &key)?;
            }
            store::delete_account_for_sync(conn, local)?;
            changes.accounts.insert(local.into());
        }
        return Ok(());
    }
    let mut p = record.value().clone();
    ensure!(
        (p["engine"] == "mail" && project::email(string(&p, "email")) == record.id)
            || (p["engine"] == "rss" && record.id.starts_with("rss-")),
        "invalid sync account identity"
    );
    let created = local.is_none();
    let local = match local {
        Some(local) => local.to_owned(),
        None => {
            let taken: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM accounts WHERE id=?1)",
                [&record.id],
                |r| r.get(0),
            )?;
            if taken {
                uuid::Uuid::new_v4().to_string()
            } else {
                record.id.clone()
            }
        }
    };
    let mut config = json_column(conn, "accounts", "config", &local)?;
    let incoming = project::account_config(&p["config"]);
    // The proxy is outside CONFIG and stays as this device set it.
    set_fields(&mut config, &incoming, project::CONFIG);
    p["config"] = config;
    upsert(conn, "accounts", "id", &local, project::ACCOUNT, &p)?;
    if created {
        // Only accounts that did not exist locally before sync receive the
        // "From sync" badge; pre-existing local accounts merged during join stay
        // unbadged.
        conn.execute(
            "INSERT OR IGNORE INTO sync_received_accounts(account) VALUES(?1)",
            [&local],
        )?;
    }
    changes.accounts.insert(local);
    Ok(())
}

fn prefs(
    conn: &Connection,
    record: &Record,
    ids: &Identities,
    changes: &mut Applied,
) -> Result<()> {
    let Some(local) = ids.local(&record.id) else {
        return Ok(());
    };
    let mut prefs = json_column(conn, "accounts", "prefs", local)?;
    let had = store::alias_smtp_secret_keys(conn, local);
    let mut fields = project::PREFS.to_vec();
    if prefs["chat_wallpaper"]["kind"] == "custom" {
        fields.retain(|&field| field != "chat_wallpaper");
    }
    set_fields(&mut prefs, &project::account_prefs(record.value()), &fields);
    conn.execute(
        "UPDATE accounts SET prefs=?2 WHERE id=?1",
        (local, prefs.to_string()),
    )?;
    // An alias removed, or given another server, on another device: the
    // password this device saved for the old server goes too.
    let has = store::alias_smtp_secret_keys(conn, local);
    for key in had.iter().filter(|key| !has.contains(key)) {
        queue_account_removal(conn, REMOVE_ALIAS_SMTP, key)?;
    }
    changes.accounts.insert(local.into());
    Ok(())
}

fn dav(
    conn: &Connection,
    record: &Record,
    ids: &Identities,
    card: bool,
    changes: &mut Applied,
) -> Result<()> {
    let (table, columns, server, affected) = if card {
        (
            "carddav_accounts",
            project::CARDDAV_ACCOUNT,
            "server",
            &mut changes.carddav_accounts,
        )
    } else {
        (
            "dav_accounts",
            project::DAV_ACCOUNT,
            "server_url",
            &mut changes.dav_accounts,
        )
    };
    let local = ids.dav_local(&record.id, card);
    if record.deleted {
        if let Some(local) = local {
            queue_account_removal(
                conn,
                if card { "remove_carddav" } else { "remove_dav" },
                local,
            )?;
            if card {
                delete(conn, table, local)?;
            } else {
                // Also how an account whose address or login was edited on
                // another device arrives: as another one.
                for calendar in crate::caldav::store::calendars(conn, local)? {
                    crate::caldav::store::drop_calendar(conn, &calendar.id)?;
                }
                crate::caldav::store::delete_account(conn, local)?;
            }
            affected.insert(local.into());
        }
        return Ok(());
    }
    let mut p = record.value().clone();
    ensure!(
        project::dav_id(string(&p, server), string(&p, "username")) == record.id,
        "invalid DAV account identity"
    );
    // A local Google CardDAV account is not synced but holds the same
    // UNIQUE(server, username) slot. Keep it rather than failing the apply.
    if card
        && local.is_none()
        && conn
            .query_row(
                "SELECT 1 FROM carddav_accounts WHERE server=?1 AND username=?2 AND google<>0",
                (string(&p, server), string(&p, "username")),
                |_| Ok(()),
            )
            .optional()?
            .is_some()
    {
        return Ok(());
    }
    let generated = || uuid::Uuid::new_v4().to_string();
    let local = local.map_or_else(generated, str::to_owned);
    if !card {
        let mut json = json_column(conn, table, "json", &local)?;
        set_fields(&mut json, &p["json"], &["sync_interval"]);
        p["json"] = json;
    }
    upsert(conn, table, "id", &local, columns, &p)?;
    affected.insert(local);
    Ok(())
}

fn collection(conn: &Connection, record: &Record, ids: &Identities, card: bool) -> Result<()> {
    let (parent, url) = split(&record.id)?;
    let Some(account) = ids.dav_local(&parent, card) else {
        return Ok(());
    };
    let table = if card {
        "carddav_books"
    } else {
        "dav_calendars"
    };
    let current: Option<String> = conn
        .query_row(
            &format!("SELECT id FROM {table} WHERE account=?1 AND url=?2"),
            (account, &url),
            |r| r.get(0),
        )
        .optional()?;
    if record.deleted {
        if let Some(id) = current {
            if card {
                delete(conn, table, &id)?;
            } else {
                crate::caldav::store::drop_calendar(conn, &id)?;
            }
        }
        return Ok(());
    }
    let id = current.unwrap_or_else(|| crate::tasks::new_id(if card { "book" } else { "cal" }));
    let mut p = record.value().clone();
    p["account"] = json!(account);
    p["url"] = json!(url);
    if card {
        // Real names are supplied by the next discovery.
        conn.execute(
            "INSERT INTO carddav_books(id,account,url,name,enabled) VALUES(?1,?2,?3,?3,?4)
             ON CONFLICT(id) DO UPDATE SET enabled=excluded.enabled",
            params![id, account, url, sql_value(&p["enabled"], "enabled")?],
        )?;
    } else {
        let mut json = json_column(conn, table, "json", &id)?;
        set_fields(&mut json, &p["json"], &["tasks_enabled", "local_color"]);
        p["json"] = json;
        use crate::caldav::store as dav;
        let enabled = || -> Result<Option<bool>> {
            Ok(dav::calendar(conn, &id)?.map(|calendar| calendar.enabled))
        };
        let before = enabled()?;
        upsert(conn, table, "id", &id, project::DAV_CALENDAR, &p)?;
        // Turned off or on elsewhere: a subscription's events go or come here
        // as they did there. None of them can be waiting to be sent.
        if crate::caldav::feed::is_feed(&url) {
            match (before, enabled()?) {
                (_, Some(false)) => dav::forget_events(conn, &id)?,
                (Some(false), Some(true)) => dav::make_due(conn, account)?,
                _ => {}
            }
        }
    }
    Ok(())
}

fn feed(conn: &Connection, record: &Record, ids: &Identities, changes: &mut Applied) -> Result<()> {
    let rows = project::rows(conn, "subscriptions", "id", &["url", "account"], "1")?;
    let current = rows
        .into_iter()
        .find(|(_, p)| project::feed_url(string(p, "url")) == record.id);
    let owner = record
        .account
        .as_deref()
        .and_then(|account| ids.local(account));
    if owner.is_none() && !record.deleted {
        return Ok(());
    }
    if let Some((id, old)) = &current {
        let old_account = string(old, "account");
        if record.deleted || owner != Some(old_account) {
            conn.execute(
                "DELETE FROM messages WHERE account=?1 AND folder=?2",
                (old_account, id),
            )?;
            delete(conn, "subscriptions", id)?;
            changes.accounts.insert(old_account.into());
            if !record.deleted {
                changes.feeds_refetched.insert(record.id.clone());
            }
        }
    }
    if let Some(owner) = owner
        && !record.deleted
    {
        let id = current
            .map(|(id, _)| id)
            .unwrap_or_else(|| crate::rss::rss_subscription_id(&record.id));
        let mut p = record.value().clone();
        p["account"] = json!(owner);
        p["url"] = json!(record.id);
        // Devices from before feed folders send none: a feed new here starts
        // in no folder, and one already here keeps its own.
        if !p["folder"].is_string() {
            p["folder"] = json!(
                conn.query_row(
                    "SELECT folder FROM subscriptions WHERE id = ?1",
                    [&id],
                    |row| row.get::<_, String>(0),
                )
                .optional()?
                .unwrap_or_default()
            );
        }
        upsert(conn, "subscriptions", "id", &id, project::FEED, &p)?;
        changes.accounts.insert(owner.into());
    }
    Ok(())
}

fn setting(conn: &Connection, record: &Record, platform: Platform, ids: &Identities) -> Result<()> {
    let Some(key) = settings::local_key(platform, &record.id) else {
        return Ok(());
    };
    if record.deleted {
        conn.execute("DELETE FROM settings WHERE key=?1", [key])?;
    } else {
        let mut p = record.value().clone();
        if settings::names_accounts(&record.id) {
            project::translate_refs(Kind::Setting, &mut p, |id| ids.resolve(id));
        }
        let (key, p) = settings::decode(platform, &record.id, p)
            .ok_or_else(|| anyhow::anyhow!("invalid sync setting value for {}", record.id))?;
        store::setting_set(conn, key, &p)?;
    }
    Ok(())
}

fn rules(conn: &Connection, records: &Records, ids: &Identities) -> Result<()> {
    let mut rules = std::collections::BTreeMap::new();
    for record in records
        .values()
        .filter(|record| record.kind == Kind::Rule && !record.deleted)
    {
        let mut p = record.value().clone();
        p["id"] = json!(record.id);
        project::translate_refs(Kind::Rule, &mut p, |id| ids.resolve(id));
        rules.insert(&record.id, serde_json::from_value(p)?);
    }
    let order = records
        .get(&(Kind::RuleOrder, "rules".into()))
        .and_then(|r| r.value().as_array());
    let mut ordered = Vec::with_capacity(rules.len());
    if let Some(order) = order {
        for id in order.iter().filter_map(Value::as_str) {
            if let Some(rule) = rules.remove(&id.to_owned()) {
                ordered.push(rule);
            }
        }
    }
    ordered.extend(rules.into_values());
    store::set_merged_rules(conn, ordered)?;
    Ok(())
}

fn local_item(conn: &Connection, record: &Record, ids: &Identities) -> Result<()> {
    let (table, columns, scope) = match record.kind {
        Kind::TaskList => ("task_lists", project::TASK_LIST, "1"),
        Kind::Task => (
            "tasks",
            project::TASK,
            "instr(list_id,'caldav:')<>1 AND instr(list_id,'google-tasklist-')<>1",
        ),
        _ => ("events", project::EVENT, "calendar='' AND invite_uid=''"),
    };
    if record.kind == Kind::TaskList && !crate::tasks::is_local_list(&record.id) {
        return Ok(());
    }
    if record.deleted {
        conn.execute(
            &format!("DELETE FROM {table} WHERE id=?1 AND {scope}"),
            [&record.id],
        )?;
    } else {
        if conn.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id=?1 AND NOT ({scope}))"),
            [&record.id],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(());
        }
        let mut p = record.value().clone();
        if matches!(record.kind, Kind::Task | Kind::TaskList) && p["created_at"].is_null() {
            p["created_at"] = json!(0);
        }
        if record.kind == Kind::Task {
            if !crate::tasks::is_local_list(string(&p, "list_id")) {
                return Ok(());
            }
            let mut json = json_column(conn, table, "json", &record.id)?;
            set_fields(&mut json, &p["json"], &["due_has_time"]);
            p["json"] = json;
        }
        project::translate_refs(record.kind, &mut p, |id| ids.resolve(id));
        upsert(conn, table, "id", &record.id, columns, &p)?;
    }
    Ok(())
}

fn pgp(conn: &Connection, record: &Record, ids: &Identities) -> Result<()> {
    match record.kind {
        Kind::PgpPeer | Kind::PgpVerified => {
            let (addr, fingerprint) = split(&record.id)?;
            if record.kind == Kind::PgpVerified {
                let verified = !record.deleted && record.value().as_i64() == Some(1);
                conn.execute(
                    "UPDATE openpgp_peer_keys SET verified=?3 WHERE addr=?1 AND fingerprint=?2",
                    params![addr, fingerprint, verified],
                )?;
            } else if record.deleted {
                conn.execute(
                    "DELETE FROM openpgp_peer_keys WHERE addr=?1 AND fingerprint=?2",
                    (&addr, &fingerprint),
                )?;
            } else {
                let bytes: Vec<u8> = serde_json::from_value(record.value().clone())?;
                let key = crate::openpgp::keys::parse_public(&bytes)?;
                ensure!(
                    crate::openpgp::keys::fingerprint_hex(&key.primary_key)
                        .eq_ignore_ascii_case(&fingerprint),
                    "invalid sync peer key fingerprint"
                );
                let bytes = super::records::peer_bytes(key)?;
                conn.execute(
                    "INSERT INTO openpgp_peer_keys(addr,fingerprint,public_key,source,first_seen,last_seen)
                    VALUES(?1,?2,?3,'imported',unixepoch(),unixepoch())
                    ON CONFLICT(addr,fingerprint) DO UPDATE SET public_key=excluded.public_key",
                    params![addr, fingerprint, bytes],
                )?;
            }
        }
        Kind::PgpAccount => {
            let (account, field) = split(&record.id)?;
            let Some(local) = ids.local(&account) else {
                return Ok(());
            };
            let enabled = record.value().as_bool().unwrap_or(false);
            if field == "sign_plain" {
                if enabled {
                    conn.execute(
                        "INSERT OR IGNORE INTO openpgp_sign_plain VALUES(?1)",
                        [local],
                    )?;
                } else {
                    conn.execute(
                        "DELETE FROM openpgp_sign_plain WHERE account_id=?1",
                        [local],
                    )?;
                }
            } else if record.deleted {
                conn.execute("DELETE FROM openpgp_accounts WHERE account_id=?1", [local])?;
            } else {
                conn.execute(
                    "INSERT INTO openpgp_accounts VALUES(?1,?2)
                    ON CONFLICT(account_id) DO UPDATE SET enabled=excluded.enabled",
                    (local, enabled),
                )?;
            }
        }
        Kind::PgpOwn => {
            if record.deleted {
                conn.execute(
                    "DELETE FROM openpgp_own_keys WHERE fingerprint=?1",
                    [&record.id],
                )?;
            } else {
                let mut p = record.value().clone();
                let Some(local) = ids.local(string(&p, "account_id")) else {
                    return Ok(());
                };
                p["account_id"] = json!(local);
                // Devices from before alias keys send no mark: one already
                // here keeps its own, unless the key became the default.
                if p["for_alias"].is_null() {
                    let kept = conn
                        .query_row(
                            "SELECT for_alias FROM openpgp_own_keys WHERE fingerprint=?1",
                            [&record.id],
                            |row| row.get::<_, i64>(0),
                        )
                        .optional()?
                        .unwrap_or_default();
                    let is_default = p["is_default"].as_i64().unwrap_or_default() != 0;
                    p["for_alias"] = json!(if is_default { 0 } else { kept });
                }
                upsert(
                    conn,
                    "openpgp_own_keys",
                    "fingerprint",
                    &record.id,
                    &project::OWN[1..],
                    &p,
                )?;
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

fn secret_target(
    conn: &Connection,
    record: &Record,
    ids: &Identities,
) -> Result<Option<(String, String)>> {
    let (kind, id) = split(&record.id)?;
    let local = match kind.as_str() {
        "mail" => {
            let local = ids.local(&id);
            if let Some(local) = local
                && !store::load_account(conn, local)?
                    .is_some_and(|creds| creds.auth_type == "password")
            {
                return Ok(None);
            }
            local
        }
        "dav" => ids.dav_local(&id, false),
        "carddav" => ids.dav_local(&id, true),
        _ => None,
    };
    Ok(local.map(|local| (kind, local.into())))
}

/// Queued removal of an alias's SMTP password (its secret key), once sync
/// has taken the alias or its server away.
const REMOVE_ALIAS_SMTP: &str = "remove_alias_smtp";

fn queue_account_removal(conn: &Connection, kind: &str, local: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO pending_secret_writes(kind,row_key) VALUES(?1,?2)",
        (kind, local),
    )?;
    Ok(())
}

pub(super) fn queue_secret(conn: &Connection, id: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM pending_secret_writes WHERE kind='account_secret' AND row_key=?1",
        [id],
    )?;
    // The row is a retry marker. The plaintext stays in the session's record
    // map and can be recovered from the log if this process stops.
    conn.execute(
        "INSERT INTO pending_secret_writes(kind,row_key) VALUES('account_secret',?1)",
        [id],
    )?;
    Ok(())
}

struct PendingSecret {
    seq: i64,
    kind: String,
    id: String,
}

impl PendingSecret {
    fn target(
        &self,
        conn: &Connection,
        record: Option<&Record>,
        seen: i64,
    ) -> Result<Option<(String, String)>> {
        if self.kind == REMOVE_ALIAS_SMTP {
            // Unless an alias has since come back with the same server.
            let mut stmt = conn.prepare("SELECT id FROM accounts")?;
            let ids = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let used = ids
                .iter()
                .any(|id| store::alias_smtp_secret_keys(conn, id).contains(&self.id));
            return Ok((!used).then(|| (self.kind.clone(), self.id.clone())));
        }
        let table = match self.kind.as_str() {
            "remove_mail" => "accounts",
            "remove_dav" => "dav_accounts",
            "remove_carddav" => "carddav_accounts",
            _ => "",
        };
        if !table.is_empty() {
            let exists: bool = conn.query_row(
                &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id=?1)"),
                [&self.id],
                |r| r.get(0),
            )?;
            return Ok((!exists).then(|| (self.kind.clone(), self.id.clone())));
        }
        let Some(record) = record else {
            return Ok(None);
        };
        if let Some(account) = &record.account
            && !super::Scope::load(conn)?.includes(account)
        {
            return Ok(None);
        }
        let Some((kind, local)) = secret_target(conn, record, &Identities::load(conn)?)? else {
            return Ok(None);
        };
        let edited: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_changes WHERE seq>?1 AND source='account_secrets' AND row_key=?2)",
            params![seen, local],
            |r| r.get(0),
        )?;
        Ok((!edited).then_some((kind, local)))
    }

    fn finish(&self, conn: &Connection) -> Result<()> {
        conn.execute("DELETE FROM pending_secret_writes WHERE seq=?1", [self.seq])?;
        Ok(())
    }
}

pub(super) fn drain_secrets(
    db: &std::sync::Mutex<Connection>,
    host: &dyn EngineHost,
    records: &Records,
    choices: &Choices,
    platform: Platform,
    keychain: &super::project::KeychainSecrets,
    seen: i64,
    changes: &mut Applied,
) -> Result<()> {
    let pending = {
        let conn = db.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT seq,kind,row_key FROM pending_secret_writes
             WHERE kind IN ('remove_mail','remove_dav','remove_carddav','remove_alias_smtp','account_secret')
             ORDER BY kind='account_secret', seq",
        )?;
        stmt.query_map([], |r| {
            Ok(PendingSecret {
                seq: r.get(0)?,
                kind: r.get(1)?,
                id: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut failure = None;
    for pending in pending {
        let removal = pending.kind != "account_secret";
        let stored = (!removal)
            .then(|| records.get(&(Kind::AccountSecret, pending.id.clone())))
            .flatten()
            .filter(|record| choices.allows(platform, record));
        // Sensitive payloads live only in the session; after a restart the
        // marker waits for rehydration to supply the password again.
        if stored.is_some_and(|record| !record.deleted && record.payload.is_none()) {
            continue;
        }
        let record = stored;
        let password = record.and_then(|r| r.value().as_str()).unwrap_or_default();
        let target = {
            let conn = db.lock().unwrap();
            let target = if removal || record.is_some() {
                pending.target(&conn, record, seen)?
            } else {
                None
            };
            // Nothing left to write: the account was removed, left the scope,
            // switched away from a password, or was edited locally.
            if target.is_none() {
                pending.finish(&conn)?;
            }
            target
        };
        let Some((kind, local)) = target else {
            continue;
        };
        let result = if host.uses_keychain() {
            (|| {
                let expected = match keychain.get(&local) {
                    Some(value) => value.clone(),
                    None => host.load_keychain_secret(&local)?,
                };
                if pending.target(&db.lock().unwrap(), record, seen)?.as_ref()
                    != Some(&(kind.clone(), local.clone()))
                {
                    return Ok(false);
                }
                let mut replacement = if removal {
                    Default::default()
                } else {
                    expected.clone()
                };
                replacement.password = password.into();
                if !host.replace_keychain_secret(&local, &expected, &replacement)? {
                    return Ok(false);
                }
                pending.finish(&db.lock().unwrap())?;
                Ok(true)
            })()
        } else {
            let conn = db.lock().unwrap();
            super::silently(&conn, |tx| {
                if pending.target(tx, record, seen)?.as_ref()
                    != Some(&(kind.clone(), local.clone()))
                {
                    return Ok(false);
                }
                if removal {
                    host.delete_secret(tx, &local)?;
                } else {
                    write_secret(tx, host, &local, password)?;
                }
                pending.finish(tx)?;
                Ok(true)
            })
        };
        match result {
            Ok(true) if !removal => {
                changes.kinds.insert(Kind::AccountSecret);
                match kind.as_str() {
                    "dav" => {
                        changes.dav_accounts.insert(local);
                    }
                    "carddav" => {
                        changes.carddav_accounts.insert(local);
                    }
                    _ => {
                        changes.accounts.insert(local);
                    }
                }
            }
            Ok(_) => {}
            Err(error) => {
                failure.get_or_insert(error);
            }
        }
    }
    failure.map_or(Ok(()), Err)
}

fn write_secret(
    conn: &Connection,
    host: &dyn EngineHost,
    local: &str,
    password: &str,
) -> Result<()> {
    let mut secret = host.load_sync_secret(conn, local)?;
    secret.password = password.into();
    if secret.is_empty() {
        host.delete_secret(conn, local)?;
    } else {
        host.store_secret(conn, local, &secret)?;
    }
    Ok(())
}

pub(super) fn materialize(
    conn: &Connection,
    records: &Records,
    changed: &BTreeSet<Key>,
    choices: &Choices,
    platform: Platform,
) -> Result<Applied> {
    use Kind::*;
    let mut applied = Applied::default();
    let mut ids = Identities::load(conn)?;
    for key in changed {
        let record = &records[key];
        match record.kind {
            Account => account(conn, record, &ids, &mut applied)?,
            DavAccount | CarddavAccount => dav(
                conn,
                record,
                &ids,
                record.kind == CarddavAccount,
                &mut applied,
            )?,
            _ => continue,
        }
        applied.kinds.insert(record.kind);
    }
    ids = Identities::load(conn)?;
    let mail_changed = applied.kinds.contains(&Account);
    let mut refresh_rules = false;
    for (key, record) in records {
        if !choices.allows(platform, record) || (!record.deleted && record.payload.is_none()) {
            continue;
        }
        let changed_record = changed.contains(key);
        let dependency = match record.kind {
            AccountPrefs | Feed | PgpAccount | PgpOwn => record
                .account
                .as_ref()
                .is_some_and(|id| changed.contains(&(Account, id.clone()))),
            DavCalendar | CarddavBook => {
                let kind = if record.kind == DavCalendar {
                    DavAccount
                } else {
                    CarddavAccount
                };
                changed.contains(&(kind, split(&record.id)?.0))
            }
            AccountSecret => {
                let (kind, id) = split(&record.id)?;
                match kind.as_str() {
                    "dav" => changed.contains(&(DavAccount, id)),
                    "carddav" => changed.contains(&(CarddavAccount, id)),
                    "mail" => changed.contains(&(Account, id)),
                    _ => false,
                }
            }
            PgpVerified => changed.contains(&(PgpPeer, record.id.clone())),
            Rule | RuleOrder | Event | Task => mail_changed,
            Setting if settings::names_accounts(&record.id) => mail_changed,
            _ => false,
        };
        if !changed_record && !dependency {
            continue;
        }
        match record.kind {
            Account | DavAccount | CarddavAccount => continue,
            AccountPrefs => prefs(conn, record, &ids, &mut applied)?,
            DavCalendar | CarddavBook => {
                collection(conn, record, &ids, record.kind == CarddavBook)?
            }
            Setting => setting(conn, record, platform, &ids)?,
            Feed => feed(conn, record, &ids, &mut applied)?,
            TaskList | Task | Event => local_item(conn, record, &ids)?,
            Rule | RuleOrder => refresh_rules = true,
            PgpPeer | PgpVerified | PgpAccount | PgpOwn => pgp(conn, record, &ids)?,
            AccountSecret => {
                queue_secret(conn, &record.id)?;
                continue;
            }
        }
        applied.kinds.insert(record.kind);
    }
    if refresh_rules {
        rules(conn, records, &ids)?;
    }
    Ok(applied)
}

impl Applied {
    pub(super) fn extend(&mut self, other: Self) {
        self.kinds.extend(other.kinds);
        self.accounts.extend(other.accounts);
        self.dav_accounts.extend(other.dav_accounts);
        self.carddav_accounts.extend(other.carddav_accounts);
        self.feeds_refetched.extend(other.feeds_refetched);
    }
}
