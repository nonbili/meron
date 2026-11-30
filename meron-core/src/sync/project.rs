//! Project only user-owned fields out of the application tables.
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, types::ValueRef};
use serde_json::{Map, Value, json};

use crate::{engine::EngineHost, store};

use super::records::Records;
use super::{
    Choices, Kind, Record,
    settings::{self, Platform},
};

pub(super) const CONFIG: &[&str] = &[
    "host",
    "port",
    "user",
    "tls",
    "starttls",
    "smtp_host",
    "smtp_port",
    "smtp_tls",
    "smtp_starttls",
    "cert_pin",
    "smtp_cert_pin",
    "auth_type",
    "oauth_client_id",
    "oauth_token_url",
    "oauth_scope",
    "proxy",
];
pub(super) const PREFS: &[&str] = &[
    "load_remote_images",
    "included_in_unified",
    "paused",
    "conversation_html",
    "save_sent_copy",
    "rss_sync_interval_minutes",
    "aliases",
    "signature",
    "color",
    "chat_wallpaper",
];
pub(super) const ACCOUNT: &[&str] = &[
    "engine",
    "provider",
    "email",
    "display_name",
    "sender_name",
    "sort_order",
    "config",
];
pub(super) const DAV_ACCOUNT: &[&str] = &["server_url", "username", "display_name", "json"];
pub(super) const DAV_CALENDAR: &[&str] = &["account", "url", "enabled", "json"];
pub(super) const CARDDAV_ACCOUNT: &[&str] = &["server", "username"];
pub(super) const CARDDAV_BOOK: &[&str] = &["account", "url", "enabled"];
pub(super) const FEED: &[&str] = &["account", "url", "title", "enabled"];
pub(super) const TASK_LIST: &[&str] = &["title", "sort_order", "created_at"];
pub(super) const TASK: &[&str] = &[
    "list_id",
    "title",
    "notes",
    "due_at",
    "completed_at",
    "sort_order",
    "created_at",
    "account",
    "thread_id",
    "message_id",
    "json",
];
pub(super) const EVENT: &[&str] = &[
    "title",
    "notes",
    "location",
    "start_at",
    "end_at",
    "all_day",
    "recurring",
    "rrule",
    "tzid",
    "account",
    "thread_id",
    "message_id",
    "recurrence_id",
    "response",
    "ics",
    "alerts",
];
pub(super) const OWN: &[&str] = &[
    "fingerprint",
    "account_id",
    "secret_key",
    "is_default",
    "added_at",
];

pub(super) fn object_fields(value: &Value, fields: &[&str]) -> Value {
    let selected: Map<_, _> = fields
        .iter()
        .filter_map(|&key| value.get(key).map(|value| (key.to_owned(), value.clone())))
        .collect();
    Value::Object(selected)
}

pub(super) fn string<'a>(p: &'a Value, key: &str) -> &'a str {
    p[key].as_str().unwrap_or_default()
}

pub(super) fn rows(
    conn: &Connection,
    table: &str,
    key: &str,
    columns: &[&str],
    scope: &str,
) -> Result<Vec<(String, Value)>> {
    let mut query = conn.prepare(&format!(
        "SELECT {key}, {} FROM {table} WHERE {scope} ORDER BY 1",
        columns.join(",")
    ))?;
    let rows = query.query_map([], |row| {
        let mut value = Map::new();
        for (i, &name) in columns.iter().enumerate() {
            let field = match row.get_ref(i + 1)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(n) => json!(n),
                ValueRef::Real(n) => json!(n),
                ValueRef::Text(bytes) => {
                    let raw = String::from_utf8_lossy(bytes);
                    if matches!(name, "config" | "prefs" | "json" | "value") {
                        serde_json::from_str(&raw).unwrap_or(Value::Null)
                    } else {
                        json!(raw)
                    }
                }
                ValueRef::Blob(bytes) => json!(bytes),
            };
            value.insert(name.into(), field);
        }
        Ok((row.get(0)?, Value::Object(value)))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(super) fn email(email: &str) -> String {
    email.trim().to_lowercase()
}

pub(super) fn feed_url(url: &str) -> String {
    let normalized = crate::rss::normalize_feed_url(url).unwrap_or_else(|_| url.trim().to_string());
    url::Url::parse(&normalized)
        .map(|url| without_url_credentials(url).to_string())
        .unwrap_or(normalized)
}

fn without_url_credentials(mut url: url::Url) -> url::Url {
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url
}

fn dav_server(raw: &str) -> String {
    crate::caldav::parse_server_url(raw)
        .map(|mut url| {
            url.set_fragment(None);
            without_url_credentials(url).to_string()
        })
        .unwrap_or_else(|_| raw.trim().to_owned())
}

fn dav_url(raw: &str) -> String {
    let server = dav_server(raw);
    url::Url::parse(&server)
        .map(|mut url| {
            let path = url.path().trim_end_matches('/').to_owned();
            url.set_path(&path);
            url.to_string()
        })
        .unwrap_or(server)
}

pub(super) fn pair(first: &str, second: &str) -> String {
    json!([first, second]).to_string()
}

pub(super) fn split(id: &str) -> Result<(String, String)> {
    Ok(serde_json::from_str(id)?)
}

pub(super) fn dav_id(server: &str, username: &str) -> String {
    pair(&dav_url(server), username.trim())
}

#[derive(Default)]
pub(super) struct Identities {
    mail: Vec<(String, String)>,
    rss: Vec<String>,
    dav: Vec<(String, String)>,
    carddav: Vec<(String, String)>,
}

fn dav_rows(conn: &Connection, carddav: bool) -> Result<Vec<(String, Value)>> {
    if carddav {
        rows(conn, "carddav_accounts", "id", CARDDAV_ACCOUNT, "google=0")
    } else {
        rows(
            conn,
            "dav_accounts",
            "id",
            DAV_ACCOUNT,
            "COALESCE(json_extract(json,'$.google'),0)=0",
        )
    }
}

impl Identities {
    pub(super) fn load(conn: &Connection) -> Result<Self> {
        let mut ids = Self::default();
        for (local, p) in rows(
            conn,
            "accounts",
            "id",
            &["engine", "email"],
            "engine IN ('mail','rss')",
        )? {
            if p["engine"] == "rss" {
                ids.rss.push(local);
            } else if !string(&p, "email").trim().is_empty() {
                ids.mail.push((local, email(string(&p, "email"))));
            }
        }
        for card in [false, true] {
            for (local, p) in dav_rows(conn, card)? {
                let server = string(&p, if card { "server" } else { "server_url" });
                let target = if card { &mut ids.carddav } else { &mut ids.dav };
                target.push((local, dav_id(server, string(&p, "username"))));
            }
        }
        Ok(ids)
    }

    pub(super) fn natural(&self, local: &str) -> Option<&str> {
        self.mail
            .iter()
            .find(|(id, _)| id == local)
            .map(|(_, natural)| natural.as_str())
            .or_else(|| self.rss.iter().find(|id| *id == local).map(String::as_str))
    }
    pub(super) fn local(&self, natural: &str) -> Option<&str> {
        self.mail
            .iter()
            .find(|(_, id)| id == natural)
            .map(|(local, _)| local.as_str())
            .or_else(|| {
                self.rss
                    .iter()
                    .find(|id| *id == natural)
                    .map(String::as_str)
            })
    }
    pub(super) fn dav_local(&self, natural: &str, card: bool) -> Option<&str> {
        let accounts = if card { &self.carddav } else { &self.dav };
        accounts
            .iter()
            .find(|(_, id)| id == natural)
            .map(|(local, _)| local.as_str())
    }

    pub(super) fn dav_natural(&self, local: &str, card: bool) -> Option<&str> {
        let accounts = if card { &self.carddav } else { &self.dav };
        accounts
            .iter()
            .find(|(id, _)| id == local)
            .map(|(_, natural)| natural.as_str())
    }

    fn reference(&self, local: &str) -> String {
        self.natural(local).unwrap_or(local).to_owned()
    }
    pub(super) fn resolve(&self, natural: &str) -> String {
        self.local(natural).unwrap_or(natural).to_owned()
    }
}

pub(super) fn translate_refs(kind: Kind, value: &mut Value, lookup: impl Fn(&str) -> String) {
    let translate = |obj: &mut Value, key: &str| {
        if let Some(value) = obj.get_mut(key)
            && let Some(id) = value.as_str()
            && !id.is_empty()
        {
            *value = json!(lookup(id));
        }
    };
    match kind {
        Kind::Task | Kind::Event => {
            let account = string(value, "account");
            if !account.is_empty() {
                let resolved = lookup(account);
                let thread = string(value, "thread_id");
                if let Some(suffix) = thread
                    .strip_prefix(account)
                    .and_then(|rest| rest.strip_prefix('#'))
                {
                    value["thread_id"] = json!(format!("{resolved}#{suffix}"));
                }
                value["account"] = json!(resolved);
            }
        }
        Kind::Rule => {
            for field in ["folder_account", "copy_account"] {
                translate(value, field);
            }
            if let Some(accounts) = value["accounts"].as_array_mut() {
                for account in accounts.iter_mut() {
                    if let Some(id) = account.as_str() {
                        *account = json!(lookup(id));
                    }
                }
                accounts.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
                accounts.dedup();
            }
        }
        Kind::Setting => {
            if let Some(boards) = value.as_array_mut() {
                for board in boards {
                    if let Some(columns) = board["columns"].as_array_mut() {
                        for column in columns {
                            translate(column, "accountId");
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

pub(super) fn proxy(value: &Value, account: bool) -> Value {
    let fields: &[&str] = if account {
        &["mode", "host", "port", "username"]
    } else {
        &["mode", "host", "port", "username", "type"]
    };
    object_fields(value, fields)
}

pub(super) fn password(value: &Value) -> Option<Value> {
    value["password"]
        .as_str()
        .filter(|p| !p.is_empty())
        .map(|p| json!(p))
}

pub(super) fn account_config(value: &Value) -> Value {
    let mut config = object_fields(value, CONFIG);
    crate::backup::redact_account_config(&mut config);
    for (key, default) in [
        ("host", json!("")),
        ("port", json!(993)),
        ("user", json!("")),
        ("tls", json!(true)),
        ("starttls", json!(false)),
        ("smtp_host", json!("")),
        ("smtp_port", json!(587)),
        ("smtp_tls", json!(true)),
        ("smtp_starttls", json!(false)),
        ("auth_type", json!("password")),
        ("oauth_client_id", json!("")),
        ("oauth_token_url", json!("")),
        ("oauth_scope", json!("")),
    ] {
        if config[key].is_null() {
            config[key] = default;
        }
    }
    for field in ["cert_pin", "smtp_cert_pin"] {
        let pin = string(&config, field).trim();
        config[field] = if pin.is_empty() {
            Value::Null
        } else {
            json!(pin.to_ascii_lowercase())
        };
    }
    let mut proxy_config = proxy(&config["proxy"], true);
    if proxy_config["mode"].is_null() {
        proxy_config["mode"] = json!("global");
    }
    config["proxy"] = proxy_config;
    config
}

pub(super) fn account_prefs(value: &Value) -> Value {
    let mut prefs = object_fields(value, PREFS);
    if prefs["chat_wallpaper"]["kind"] != "preset" {
        prefs.as_object_mut().unwrap().remove("chat_wallpaper");
    }
    prefs
}

pub(super) type Sources = std::collections::BTreeMap<String, Records>;

pub(super) fn add(
    out: &mut Sources,
    source: &str,
    kind: Kind,
    id: String,
    account: Option<String>,
    value: Value,
) {
    let record = Record::new(kind, id, account, value);
    out.entry(source.into())
        .or_default()
        .insert(record.key(), record);
}

pub(super) fn ordinary(conn: &Connection, platform: Platform) -> Result<Sources> {
    use Kind::*;
    let ids = Identities::load(conn)?;
    let mut out = Sources::new();
    for (local, mut value) in rows(conn, "accounts", "id", ACCOUNT, "engine IN ('mail','rss')")? {
        let Some(id) = ids.natural(&local) else {
            continue;
        };
        value["config"] = account_config(&value["config"]);
        if value["engine"] == "mail" {
            value["email"] = json!(id);
        }
        add(
            &mut out,
            "accounts",
            Account,
            id.into(),
            Some(id.into()),
            value,
        );
    }
    for (local, p) in rows(
        conn,
        "accounts",
        "id",
        &["prefs"],
        "engine IN ('mail','rss')",
    )? {
        let Some(id) = ids.natural(&local) else {
            continue;
        };
        add(
            &mut out,
            "accounts.prefs",
            AccountPrefs,
            id.into(),
            Some(id.into()),
            account_prefs(&p["prefs"]),
        );
    }
    for card in [false, true] {
        let (parent, child, parent_kind, child_kind, columns, parents) = if card {
            (
                "carddav_accounts",
                "carddav_books",
                CarddavAccount,
                CarddavBook,
                CARDDAV_BOOK,
                &ids.carddav,
            )
        } else {
            (
                "dav_accounts",
                "dav_calendars",
                DavAccount,
                DavCalendar,
                DAV_CALENDAR,
                &ids.dav,
            )
        };
        for (_, mut p) in dav_rows(conn, card)? {
            let server = if card { "server" } else { "server_url" };
            let identity = dav_id(string(&p, server), string(&p, "username"));
            p[server] = json!(dav_server(string(&p, server)));
            p["username"] = json!(string(&p, "username").trim());
            if !card {
                p["json"] = object_fields(&p["json"], &["sync_interval"]);
            }
            add(&mut out, parent, parent_kind, identity, None, p);
        }
        for (_, mut p) in rows(conn, child, "id", columns, "1")? {
            let Some((_, natural)) = parents
                .iter()
                .find(|(local, _)| local == string(&p, "account"))
            else {
                continue;
            };
            p["account"] = json!(natural);
            if !card {
                p["json"] = object_fields(&p["json"], &["tasks_enabled", "local_color"]);
            }
            add(
                &mut out,
                child,
                child_kind,
                pair(natural, string(&p, "url")),
                None,
                p,
            );
        }
    }
    for (_, mut p) in rows(conn, "subscriptions", "id", FEED, "1")? {
        let Some(account) = ids.natural(string(&p, "account")) else {
            continue;
        };
        let url = feed_url(string(&p, "url"));
        p["url"] = json!(url);
        p["account"] = json!(account);
        add(
            &mut out,
            "subscriptions",
            Feed,
            url,
            Some(account.into()),
            p,
        );
    }
    for (table, kind, columns, scope) in [
        ("task_lists", TaskList, TASK_LIST, "1"),
        ("tasks", Task, TASK, "1"),
        ("events", Event, EVENT, "calendar='' AND invite_uid=''"),
    ] {
        for (id, mut p) in rows(conn, table, "id", columns, scope)? {
            let list = if kind == TaskList {
                &id
            } else {
                string(&p, "list_id")
            };
            if kind != Event && !crate::tasks::is_local_list(list) {
                continue;
            }
            if kind == Task {
                p["json"] = object_fields(&p["json"], &["due_has_time"]);
            }
            translate_refs(kind, &mut p, |local| ids.reference(local));
            add(&mut out, table, kind, id, None, p);
        }
    }
    for (key, p) in rows(conn, "settings", "key", &["value"], "1")? {
        let Some((key, mut p)) = settings::encode(platform, &key, p["value"].clone()) else {
            continue;
        };
        if key == "proxy" {
            p = proxy(&p, false);
        }
        if key == "kanban_boards" {
            translate_refs(Setting, &mut p, |local| ids.reference(local));
        }
        add(&mut out, "settings", Setting, key.into(), None, p);
    }
    let rules = store::rules_for_editing(conn)?;
    let rules_exist: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM settings WHERE key='rules')",
        [],
        |r| r.get(0),
    )?;
    if rules_exist {
        let order: Vec<_> = rules.iter().map(|rule| &rule.id).collect();
        add(
            &mut out,
            "settings",
            RuleOrder,
            "rules".into(),
            None,
            json!(order),
        );
    }
    for rule in rules {
        let mut p = serde_json::to_value(&rule)?;
        translate_refs(Rule, &mut p, |local| ids.reference(local));
        add(&mut out, "settings", Rule, rule.id, None, p);
    }
    for (source, columns, kind, field) in [
        (
            "openpgp_peer_keys",
            &["public_key"][..],
            PgpPeer,
            "public_key",
        ),
        (
            "openpgp_peer_keys.verified",
            &["verified"][..],
            PgpVerified,
            "verified",
        ),
    ] {
        for (key, p) in rows(
            conn,
            "openpgp_peer_keys",
            "json_array(addr,fingerprint)",
            columns,
            "1",
        )? {
            let value = if kind == PgpPeer {
                let bytes = serde_json::from_value::<Vec<u8>>(p[field].clone())?;
                let public = crate::openpgp::keys::parse_public(&bytes)?;
                serde_json::to_value(super::records::peer_bytes(public)?)?
            } else {
                p[field].clone()
            };
            add(&mut out, source, kind, key, None, value);
        }
    }
    for (source, key, columns) in [
        ("openpgp_accounts", "enabled", &["enabled"][..]),
        ("openpgp_sign_plain", "sign_plain", &["account_id"][..]),
    ] {
        for (local, p) in rows(conn, source, "account_id", columns, "1")? {
            let Some(id) = ids.natural(&local) else {
                continue;
            };
            let enabled = key == "sign_plain" || p["enabled"].as_i64() == Some(1);
            add(
                &mut out,
                source,
                PgpAccount,
                pair(id, key),
                Some(id.into()),
                json!(enabled),
            );
        }
    }
    Ok(out)
}

pub(super) struct PasswordTarget {
    pub local: String,
    kind: &'static str,
    natural: String,
}

pub(super) fn password_targets(
    conn: &Connection,
    choices: &Choices,
) -> Result<Vec<PasswordTarget>> {
    let mut targets = Vec::new();
    if !choices.passwords {
        return Ok(targets);
    }
    let ids = Identities::load(conn)?;
    if choices.mail_accounts {
        for (local, natural) in ids.mail {
            if choices.scope.includes(&natural)
                && store::load_account(conn, &local)?
                    .is_some_and(|creds| creds.auth_type == "password")
            {
                targets.push(PasswordTarget {
                    local,
                    kind: "mail",
                    natural,
                });
            }
        }
    }
    if choices.dav_accounts {
        for (kind, accounts) in [("dav", ids.dav), ("carddav", ids.carddav)] {
            targets.extend(accounts.into_iter().map(|(local, natural)| PasswordTarget {
                local,
                kind,
                natural,
            }));
        }
    }
    Ok(targets)
}

pub(super) type KeychainSecrets = std::collections::BTreeMap<String, crate::secrets::Secrets>;

pub(super) fn sensitive(
    conn: &Connection,
    host: &dyn EngineHost,
    keychain: &KeychainSecrets,
    choices: &Choices,
    platform: Platform,
) -> Result<Sources> {
    let ids = Identities::load(conn)?;
    let mut out = Sources::new();
    if choices.passwords {
        for target in password_targets(conn, choices)? {
            let secret = if host.uses_keychain() {
                keychain
                    .get(&target.local)
                    .ok_or_else(|| anyhow::anyhow!("missing keychain capture"))?
                    .clone()
            } else {
                host.load_sync_secret(conn, &target.local)?
            };
            if !secret.password.is_empty() {
                add(
                    &mut out,
                    "account_secrets",
                    Kind::AccountSecret,
                    pair(target.kind, &target.natural),
                    (target.kind == "mail").then_some(target.natural),
                    json!(secret.password),
                );
            }
        }
        for (local, p) in rows(conn, "accounts", "id", &["config"], "engine='mail'")? {
            let Some(natural) = ids.natural(&local) else {
                continue;
            };
            if !choices.mail_accounts || !choices.scope.includes(natural) {
                continue;
            }
            if let Some(p) = password(&p["config"]["proxy"]) {
                add(
                    &mut out,
                    "accounts.proxy_password",
                    Kind::AccountSecret,
                    pair("proxy", natural),
                    Some(natural.into()),
                    p,
                );
            }
        }
        if choices.settings && settings::local_key(platform, "proxy").is_some() {
            let value: Option<String> = conn
                .query_row("SELECT value FROM settings WHERE key='proxy'", [], |r| {
                    r.get(0)
                })
                .optional()?;
            if let Some(raw) = value
                && let Some(p) = password(&serde_json::from_str(&raw)?)
            {
                add(
                    &mut out,
                    "settings.proxy_password",
                    Kind::AccountSecret,
                    pair("global_proxy", ""),
                    None,
                    p,
                );
            }
        }
    }
    if choices.pgp_own && choices.openpgp {
        // Restrict the byte read to the selected accounts.
        let sql = format!(
            "SELECT {} FROM openpgp_own_keys WHERE account_id=?1 ORDER BY fingerprint",
            OWN.join(",")
        );
        let mut stmt = conn.prepare(&sql)?;
        for (local, natural) in &ids.mail {
            if !choices.scope.includes(natural) {
                continue;
            }
            let rows = stmt.query_map([local], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Vec<u8>>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })?;
            for row in rows {
                let (fingerprint, key, is_default, added_at) = row?;
                add(
                    &mut out,
                    "openpgp_own_keys",
                    Kind::PgpOwn,
                    fingerprint,
                    Some(natural.clone()),
                    json!({"account_id": natural, "secret_key": key, "is_default": is_default, "added_at": added_at}),
                );
            }
        }
    }
    Ok(out)
}

pub(super) fn directory(conn: &Connection) -> Result<Vec<super::AccountDirectoryEntry>> {
    let ids = Identities::load(conn)?;
    let mut entries = Vec::new();
    for (local, p) in rows(
        conn,
        "accounts",
        "id",
        &["engine", "email", "avatar_url"],
        "engine IN ('mail','rss')",
    )? {
        let Some(id) = ids.natural(&local) else {
            continue;
        };
        let url = url::Url::parse(string(&p, "avatar_url"))
            .ok()
            .filter(|url| {
                matches!(url.scheme(), "http" | "https")
                    && url.username().is_empty()
                    && url.password().is_none()
            });
        entries.push(super::AccountDirectoryEntry {
            id: id.into(),
            engine: string(&p, "engine").into(),
            email: email(string(&p, "email")),
            avatar_url: url.map(|url| url.to_string()).unwrap_or_default(),
        });
    }
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(entries)
}
