//! Calendars published at an address (an iCalendar or webcal URL): no login,
//! read-only, one file with every event in it.
//!
//! A subscription is kept as a CalDAV account with a single read-only
//! calendar, so showing, colouring, syncing and removing it work as for any
//! other. What tells it apart is its address: `webcals://` for one fetched
//! over https, `webcal://` for one over plain http. That address syncs
//! between devices as an account's server does, and with it what it is.
//!
//! The address is often the only secret guarding a private calendar, so
//! errors name its host alone.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use ureq::RequestExt as _;
use url::Url;

use super::store::{self, DavAccount, DavCalendar, DavObject};
use super::sync::{Db, Report};
use super::{CONNECT_TIMEOUT, Calendar, ics};
use crate::calendar::transfer::{self, Published};
use crate::store as db;

/// The largest calendar file read.
const MAX_BODY_BYTES: u64 = 16 * 1024 * 1024;

/// Minutes between refreshes of a new subscription: publishers change
/// theirs rarely, and some refuse those who ask often.
pub const DEFAULT_INTERVAL: i64 = 60;

/// Whether an account's (or calendar's) stored address is a subscription's.
pub fn is_feed(url: &str) -> bool {
    url.starts_with("webcal://") || url.starts_with("webcals://")
}

/// The addresses to store for what the user typed, the one to try first
/// leading. `webcal://` means plain http, but nearly every publisher also
/// answers on https, so that goes first.
fn addresses(typed: &str) -> Result<Vec<String>> {
    let typed = typed.trim();
    let (scheme, rest) = typed.split_once("://").unwrap_or(("https", typed));
    let schemes: &[&str] = match scheme.to_ascii_lowercase().as_str() {
        "https" | "webcals" => &["https"],
        "webcal" => &["https", "http"],
        "http" => &["http"],
        _ => bail!("A calendar address starts with https:// or webcal://"),
    };
    schemes
        .iter()
        .map(|scheme| {
            let mut url = Url::parse(&format!("{scheme}://{rest}"))
                .ok()
                .filter(|url| url.host_str().is_some_and(|host| !host.is_empty()))
                .ok_or_else(|| anyhow!("This is not a calendar address"))?;
            if !url.username().is_empty() || url.password().is_some() {
                bail!("A calendar address with a username and password is not supported");
            }
            url.set_fragment(None);
            Ok(match url.as_str().strip_prefix("https") {
                Some(rest) => format!("webcals{rest}"),
                None => format!("webcal{}", &url.as_str()["http".len()..]),
            })
        })
        .collect()
}

/// Where a stored address is fetched from.
fn fetch_url(address: &str) -> Result<Url> {
    let url = match address.strip_prefix("webcals://") {
        Some(rest) => format!("https://{rest}"),
        None => address.replacen("webcal://", "http://", 1),
    };
    Url::parse(&url).map_err(|_| anyhow!("This is not a calendar address"))
}

/// A stored address as it is fetched, to show and to copy.
pub fn shown_url(address: &str) -> String {
    fetch_url(address).map_or_else(|_| address.to_string(), |url| url.to_string())
}

/// The host a subscription without a name goes by.
pub fn host(address: &str) -> String {
    fetch_url(address)
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
        .unwrap_or_default()
}

/// What a server said to send back to ask for changes only.
#[derive(Debug, Default)]
struct Validators {
    etag: String,
    last_modified: String,
}

struct Fetched {
    published: Published,
    validators: Validators,
}

/// The publisher asked not to be asked again for a while.
#[derive(Debug)]
struct Throttled {
    host: String,
    status: u16,
    retry_after: i64,
}

impl std::fmt::Display for Throttled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} is limiting requests ({}).", self.host, self.status)
    }
}

impl std::error::Error for Throttled {}

/// The host is there but takes no connections on that port. It may be one the
/// publisher redirected to: see [`refuses`].
#[derive(Debug)]
struct Refused(String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Could not reach {}: connection refused", self.0)
    }
}

impl std::error::Error for Refused {}

/// Seconds to leave a publisher alone that does not say how long.
const DEFAULT_RETRY_AFTER: i64 = 30 * 60;

/// The body as text, in the charset its Content-Type names, or UTF-8.
fn decode(body: &[u8], content_type: &str) -> String {
    let charset = content_type
        .split(';')
        .skip(1)
        .filter_map(|param| param.split_once('='))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("charset"))
        .and_then(|(_, label)| {
            charset::Charset::for_label(label.trim().trim_matches('"').as_bytes())
        });
    match charset {
        Some(charset) => charset.decode(body).0.into_owned(),
        None => String::from_utf8_lossy(body).into_owned(),
    }
}

/// Whether the host of `address` itself takes no connections there, and not
/// one it redirects to.
fn refuses(address: &str) -> bool {
    let (Ok(url), Ok(agent)) = (
        fetch_url(address),
        crate::proxy::agent_for(crate::proxy::global().as_ref()),
    ) else {
        return false;
    };
    let asked = agent
        .get(url.as_str())
        .config()
        .http_status_as_error(false)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .timeout_global(Some(CONNECT_TIMEOUT))
        .build()
        .call();
    matches!(asked, Err(ureq::Error::Io(err)) if err.kind() == std::io::ErrorKind::ConnectionRefused)
}

/// Read the calendar at `address`; `None` when it is as `known` had it.
fn fetch(address: &str, known: &Validators) -> Result<Option<Fetched>> {
    let url = fetch_url(address)?;
    let host = url.host_str().unwrap_or_default();
    let mut request = ureq::http::Request::builder()
        .method("GET")
        .uri(url.as_str())
        .header("Accept", "text/calendar, */*;q=0.5");
    if !known.etag.is_empty() {
        request = request.header("If-None-Match", &known.etag);
    }
    if !known.last_modified.is_empty() {
        request = request.header("If-Modified-Since", &known.last_modified);
    }
    let agent = crate::proxy::agent_for(crate::proxy::global().as_ref())?;
    let mut response = request
        .body(())
        .map_err(|_| anyhow!("This is not a calendar address"))?
        .with_agent(&agent)
        .configure()
        .http_status_as_error(false)
        // Nor may a redirect take a private address out of https.
        .https_only(url.scheme() == "https")
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(Duration::from_secs(120)))
        .run()
        .map_err(|err| match err {
            // This one repeats the address, or the one redirected to.
            ureq::Error::BadUri(_) => anyhow!("{host} sent an address that cannot be read"),
            // So does this one.
            ureq::Error::RequireHttpsOnly(_) => {
                anyhow!("{host} sends this calendar over a connection that is not secure")
            }
            ureq::Error::Io(err) if err.kind() == std::io::ErrorKind::ConnectionRefused => {
                Refused(host.to_string()).into()
            }
            err if super::unreachable(&err) => anyhow!("Could not reach {host}: {err}"),
            err => anyhow!("Could not read the calendar from {host}: {err}"),
        })?;
    let status = response.status().as_u16();
    if status == 304 {
        return Ok(None);
    }
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string()
    };
    let retry_after = super::retry_after_seconds(&header("retry-after"), db::now_unix());
    if status == 429 || (status == 503 && retry_after.is_some()) {
        return Err(Throttled {
            host: host.to_string(),
            status,
            retry_after: retry_after.unwrap_or(DEFAULT_RETRY_AFTER).max(60),
        }
        .into());
    }
    match status {
        200 => {}
        401 | 403 => bail!("{host} does not allow reading this calendar ({status})"),
        404 | 410 => bail!("There is no calendar at this address ({status})"),
        _ => bail!("{host} answered {status}"),
    }
    let validators = Validators {
        etag: header("etag"),
        last_modified: header("last-modified"),
    };
    let content_type = header("content-type");
    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_BODY_BYTES)
        .read_to_vec()
        .with_context(|| format!("Could not read the calendar from {host}"))?;
    let published = transfer::published(&decode(&body, &content_type))
        .with_context(|| format!("{host} did not send a calendar"))?;
    Ok(Some(Fetched {
        published,
        validators,
    }))
}

/// Subscribe to the calendar at `typed`, once it has been read. One already
/// subscribed to only takes the name given. Returns the account's id.
pub fn subscribe(db: &impl Db, typed: &str, name: &str) -> Result<String> {
    let candidates = addresses(typed)?;
    let existing = |conn: &rusqlite::Connection| -> Result<Option<DavAccount>> {
        let known = store::accounts(conn)?
            .into_iter()
            .find(|account| candidates.contains(&account.server_url));
        let Some(mut account) = known else {
            return Ok(None);
        };
        if !name.trim().is_empty() && account.display_name != name.trim() {
            account.display_name = name.trim().to_string();
            store::save_account(conn, &account)?;
        }
        Ok(Some(account))
    };
    if let Some(account) = db.with(existing)? {
        return Ok(account.id);
    }
    let mut failure = None;
    let mut found = None;
    for address in &candidates {
        match fetch(address, &Validators::default()) {
            Ok(Some(fetched)) => {
                found = Some((address, fetched));
                break;
            }
            Ok(None) => {}
            // The first is the one to report: https, where both were tried.
            // Plain http is only for a host that refuses https connections:
            // any other failure may pass, while the choice made here stays,
            // sending a private address in the clear ever after.
            Err(err) => {
                let no_https = err.is::<Refused>() && refuses(address);
                failure.get_or_insert(err);
                if !no_https {
                    break;
                }
            }
        }
    }
    let Some((address, fetched)) = found else {
        return Err(failure.unwrap_or_else(|| anyhow!("There is no calendar at this address")));
    };
    db.with(|conn| {
        // Another attempt finished first while this one was reading.
        if let Some(account) = existing(conn)? {
            return Ok(account.id);
        }
        let account = DavAccount {
            id: crate::tasks::new_id("dav"),
            server_url: address.clone(),
            // Left empty, it goes by the publisher's name for it.
            display_name: name.trim().to_string(),
            ..Default::default()
        };
        let tx = conn.unchecked_transaction()?;
        store::save_account(&tx, &account)?;
        store::set_sync_interval(&tx, &account.id, DEFAULT_INTERVAL)?;
        take_in(&tx, &account, &fetched)?;
        store::record_sync(&tx, &account.id, "")?;
        tx.commit()?;
        Ok(account.id)
    })
}

/// Bring a subscription in line with what its publisher has now. The caller
/// holds the account's sync guard.
pub fn sync_account(db: &impl Db, account: &DavAccount) -> Report {
    let mut report = Report::default();
    let mut retry_at = 0;
    // Before reading, so a slow one is not found due again meanwhile.
    let _ = db.with(|conn| store::record_attempt(conn, &account.id));
    match refresh(db, account) {
        Ok(changed) => report.pulled = changed,
        Err(err) => {
            if let Some(throttled) = err.downcast_ref::<Throttled>() {
                retry_at = db::now_unix().saturating_add(throttled.retry_after);
            }
            report.error = format!("{err:#}");
        }
    }
    if let Err(err) =
        db.with(|conn| store::record_sync_with_retry(conn, &account.id, &report.error, retry_at, 0))
        && report.error.is_empty()
    {
        report.error = format!("{err:#}");
    }
    report
}

fn refresh(db: &impl Db, account: &DavAccount) -> Result<usize> {
    let calendar = db
        .with(|conn| store::calendars(conn, &account.id))?
        .into_iter()
        .next();
    // Turned off: nothing of it is kept here to bring up to date.
    if calendar.as_ref().is_some_and(|calendar| !calendar.enabled) {
        return Ok(0);
    }
    let known = calendar.map_or_else(Validators::default, |calendar| Validators {
        etag: calendar.ctag,
        last_modified: calendar.sync_token,
    });
    let Some(fetched) = fetch(&account.server_url, &known)? else {
        return Ok(0);
    };
    db.with(|conn| {
        // Removed meanwhile, by device sync: nothing to bring back.
        if store::account(conn, &account.id)?.is_none() {
            return Ok(0);
        }
        let tx = conn.unchecked_transaction()?;
        let changed = take_in(&tx, account, &fetched)?;
        tx.commit()?;
        Ok(changed)
    })
}

/// A published colour as `#rrggbb`: Apple's carries an alpha after it, and the
/// standard `COLOR` is a CSS name.
fn hex_color(published: &str) -> String {
    match cssparser::color::parse_named_color(published) {
        Ok((r, g, b)) => format!("#{r:02x}{g:02x}{b:02x}"),
        Err(()) => published.chars().take(7).collect(),
    }
}

/// Make the account's calendar what was published. Returns how many events
/// changed, counting a new name or colour as one.
fn take_in(conn: &rusqlite::Connection, account: &DavAccount, fetched: &Fetched) -> Result<usize> {
    let published = &fetched.published;
    let looks = |calendar: &DavCalendar| (calendar.name.clone(), calendar.color.clone());
    let before = store::calendars(conn, &account.id)?.first().map(looks);
    let calendar = store::reconcile_calendars(
        conn,
        &account.id,
        &[Calendar {
            url: account.server_url.clone(),
            name: match published.name.as_str() {
                "" => host(&account.server_url),
                name => name.to_string(),
            },
            color: hex_color(&published.color),
            components: vec!["VEVENT".into()],
            read_only: true,
            ..Default::default()
        }],
    )?
    .into_iter()
    .next()
    .ok_or_else(|| anyhow!("the subscription's calendar is missing"))?;
    let mut changed = usize::from(before != Some(looks(&calendar)));
    // Turned off while it was being read.
    if !calendar.enabled {
        return Ok(changed);
    }

    let mut known: HashMap<String, DavObject> = store::objects(conn, &calendar.id)?
        .into_iter()
        .map(|object| (object.url.clone(), object))
        .collect();
    for (key, object) in &published.objects {
        let etag = transfer::fingerprint(object);
        let before = known.remove(key);
        if before.as_ref().is_some_and(|before| before.etag == etag) {
            continue;
        }
        let existing = match &before {
            Some(before) if !before.local_id.is_empty() => db::event(conn, &before.local_id)?,
            _ => None,
        };
        let mut local_id = String::new();
        if let Some(mut event) = ics::event_from_ics(object) {
            event.id = existing
                .as_ref()
                .map(|event| event.id.clone())
                .unwrap_or_else(|| crate::tasks::new_id("event"));
            event.calendar = calendar.id.clone();
            // Alerts are this device's.
            event.alerts = existing.and_then(|event| event.alerts);
            local_id = db::save_event(conn, &event)?.id;
            changed += 1;
        } else if let Some(event) = existing {
            changed += usize::from(db::delete_event(conn, &event.id)?);
        }
        store::save_object(
            conn,
            &DavObject {
                calendar: calendar.id.clone(),
                url: key.clone(),
                etag,
                local_id,
                ..Default::default()
            },
        )?;
    }
    for object in known.into_values() {
        store::delete_object(conn, &calendar.id, &object.url)?;
        if !object.local_id.is_empty() {
            changed += usize::from(db::delete_event(conn, &object.local_id)?);
        }
    }
    store::set_synced(
        conn,
        &calendar.id,
        &fetched.validators.etag,
        &fetched.validators.last_modified,
        true,
    )?;
    Ok(changed)
}

#[cfg(test)]
mod tests;
