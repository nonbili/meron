//! WebDAV transport for the encrypted sync store.

use std::{
    collections::HashMap,
    fmt,
    sync::Mutex,
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use ureq::{RequestExt, http::Response};
use url::Url;
use zeroize::Zeroizing;

use crate::{caldav, caldav::xml, proxy};

use super::{Store, folder};

const PROPERTIES: &[u8] = br#"<propfind xmlns="DAV:"><prop><getetag/><getlastmodified/><resourcetype/></prop></propfind>"#;
/// Upper bound for one downloaded sync file (snapshots included).
const MAX_FILE_BYTES: u64 = 1 << 30;

/// How this device reaches the WebDAV server. Device-local: it never syncs,
/// since one device may sit behind a proxy that another can't use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyMode {
    /// Follow the app-wide proxy setting.
    #[default]
    Global,
    /// Connect directly even when an app-wide proxy is set.
    Direct,
}

impl ProxyMode {
    fn route(self) -> Option<proxy::ProxyConfig> {
        match self {
            Self::Global => proxy::global(),
            Self::Direct => None,
        }
    }

    fn agent(self, route: Option<&proxy::ProxyConfig>) -> Result<ureq::Agent> {
        match self {
            Self::Global => proxy::agent_for(route),
            Self::Direct => Ok(proxy::direct_agent()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    Auth,
    Unreachable,
    Other,
}

#[derive(Debug)]
struct DavError(ErrorKind, String);

impl fmt::Display for DavError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            ErrorKind::Auth => f.write_str("WebDAV sign-in failed"),
            ErrorKind::Unreachable => f.write_str("Can't reach the WebDAV server"),
            ErrorKind::Other => write!(f, "WebDAV {}", self.1),
        }
    }
}

impl std::error::Error for DavError {}

impl ErrorKind {
    pub(super) fn of(error: &anyhow::Error) -> Self {
        error
            .downcast_ref::<DavError>()
            .map_or(Self::Other, |e| e.0)
    }
}

fn status_error(method: &str, status: u16) -> anyhow::Error {
    let kind = match status {
        401 | 403 => ErrorKind::Auth,
        408 | 504 => ErrorKind::Unreachable,
        _ => ErrorKind::Other,
    };
    DavError(kind, format!("{method} returned HTTP {status}")).into()
}

fn request_error(method: &str, error: ureq::Error) -> anyhow::Error {
    let kind = if caldav::unreachable(&error)
        || matches!(error, ureq::Error::Timeout(_))
        || matches!(&error, ureq::Error::Io(e) if matches!(
            e.kind(),
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::ConnectionAborted | std::io::ErrorKind::UnexpectedEof
        )) {
        ErrorKind::Unreachable
    } else {
        ErrorKind::Other
    };
    DavError(kind, format!("{method} request failed")).into()
}

#[derive(Clone)]
struct Entry {
    name: String,
    collection: bool,
    etag: Option<String>,
    modified: Option<SystemTime>,
}

fn path_segments(url: &Url) -> Option<Vec<String>> {
    let mut path = url.path_segments()?.collect::<Vec<_>>();
    if path.last() == Some(&"") {
        path.pop();
    }
    path.into_iter()
        .map(|part| {
            let part = percent_decode_str(part).decode_utf8().ok()?;
            if matches!(part.as_ref(), "" | "." | "..") || part.contains(['/', '\\', '\0']) {
                return None;
            }
            Some(part.into_owned())
        })
        .collect()
}

fn parse_listing(url: &Url, body: &str) -> Result<Vec<Entry>> {
    let directory = path_segments(url).context("invalid WebDAV directory path")?;
    let mut entries = Vec::new();
    for response in xml::parse_multistatus(body)?.responses {
        let Ok(resolved) = url.join(&response.href) else {
            continue;
        };
        if resolved.origin() != url.origin()
            || resolved.query().is_some()
            || resolved.fragment().is_some()
        {
            continue;
        }
        let Some(path) = path_segments(&resolved) else {
            continue;
        };
        let Some(relative) = path.strip_prefix(directory.as_slice()) else {
            continue;
        };
        if relative.len() > 1 {
            continue;
        }
        if let Some(status) = response
            .status
            .filter(|status| !(200..300).contains(status))
        {
            if relative.is_empty() || matches!(status, 401 | 403) {
                return Err(status_error("PROPFIND", status));
            }
            continue;
        }
        let Some(kind) = response.prop(xml::DAV, "resourcetype") else {
            continue;
        };
        entries.push(Entry {
            name: relative.first().cloned().unwrap_or_default(),
            collection: kind.child(xml::DAV, "collection").is_some(),
            etag: response.prop_text(xml::DAV, "getetag").map(str::to_owned),
            modified: response
                .prop_text(xml::DAV, "getlastmodified")
                .and_then(|value| chrono::DateTime::parse_from_rfc2822(value).ok())
                .map(SystemTime::from),
        });
    }
    Ok(entries)
}

#[derive(Default)]
struct Cache {
    listings: HashMap<String, Vec<Entry>>,
    // The tag comes from the same GET response as the bytes.
    files: HashMap<String, (String, Vec<u8>)>,
}

pub struct WebDavStore {
    root: Url,
    username: String,
    password: Zeroizing<String>,
    agent: ureq::Agent,
    proxy: ProxyMode,
    /// What `agent` was built for, so `begin` rebuilds it only on a change.
    applied: (ProxyMode, Option<proxy::ProxyConfig>),
    cache: Mutex<Cache>,
}

impl WebDavStore {
    pub(super) fn open(
        url: &str,
        username: &str,
        password: &str,
        group: &str,
        proxy: ProxyMode,
    ) -> Result<Self> {
        let mut root = Url::parse(url.trim()).map_err(|_| anyhow::anyhow!("Invalid WebDAV URL"))?;
        ensure!(
            matches!(root.scheme(), "http" | "https")
                && root.host_str().is_some()
                && root.username().is_empty()
                && root.password().is_none()
                && root.query().is_none()
                && root.fragment().is_none()
                && path_segments(&root).is_some(),
            "Invalid WebDAV URL"
        );
        ensure!(
            !username.is_empty() && !username.contains(':'),
            "Invalid WebDAV username"
        );
        ensure!(folder::id(group, 32), "invalid sync group id");
        root.path_segments_mut()
            .unwrap()
            .pop_if_empty()
            .extend(["meron-sync", group, ""]);
        let route = proxy.route();
        Ok(Self {
            root,
            username: username.to_owned(),
            password: Zeroizing::new(password.to_owned()),
            agent: proxy.agent(route.as_ref())?,
            proxy,
            applied: (proxy, route),
            cache: Mutex::default(),
        })
    }

    pub(super) fn password(&self) -> &str {
        &self.password
    }

    /// Switch routes, failing without a change when the new one's agent
    /// can't be built.
    pub(super) fn set_proxy(&mut self, proxy: ProxyMode) -> Result<()> {
        let route = proxy.route();
        self.agent = proxy.agent(route.as_ref())?;
        self.proxy = proxy;
        self.applied = (proxy, route);
        Ok(())
    }

    pub(super) fn begin(&mut self) -> Result<()> {
        // The app-wide proxy may have changed since the agent was built.
        if (self.proxy, self.proxy.route()) != self.applied {
            self.set_proxy(self.proxy)?;
        }
        self.cache.get_mut().unwrap().listings.clear();
        Ok(())
    }

    pub(super) fn validate(&self, create: bool) -> Result<()> {
        if self.propfind(&self.root)?.is_some() {
            return Ok(());
        }
        ensure!(create, "WebDAV sync group folder not found");
        self.make_collection(&self.root)?;
        ensure!(
            self.propfind(&self.root)?.is_some(),
            "WebDAV sync group folder not found"
        );
        Ok(())
    }

    fn url(&self, path: &str, directory: bool) -> Url {
        let mut url = self.root.clone();
        if !path.is_empty() {
            let mut parts = url.path_segments_mut().unwrap();
            parts.pop_if_empty().extend(path.split('/'));
            if directory {
                parts.push("");
            }
        }
        url
    }

    fn request(
        &self,
        method: &str,
        url: &Url,
        headers: &[(&str, &str)],
        body: &[u8],
        allowed: &[u16],
    ) -> Result<Response<ureq::Body>> {
        if self.password.is_empty() {
            return Err(status_error(method, 401));
        }
        let credentials = Zeroizing::new(format!("{}:{}", self.username, self.password.as_str()));
        let encoded = Zeroizing::new(STANDARD.encode(credentials.as_bytes()));
        let authorization = Zeroizing::new(format!("Basic {}", encoded.as_str()));
        let mut request = ureq::http::Request::builder()
            .method(method)
            .uri(url.as_str())
            .header("Authorization", authorization.as_str());
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = request
            .body(body)
            .context("build WebDAV request")?
            .with_agent(&self.agent)
            .configure()
            .allow_non_standard_methods(true)
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(25)))
            .run()
            .map_err(|err| request_error(method, err))?;
        let status = response.status().as_u16();
        if !response.status().is_success() && !allowed.contains(&status) {
            return Err(status_error(method, status));
        }
        Ok(response)
    }

    fn propfind(&self, url: &Url) -> Result<Option<Vec<Entry>>> {
        let mut response = self.request(
            "PROPFIND",
            url,
            &[
                ("Depth", "1"),
                ("Content-Type", "application/xml; charset=utf-8"),
            ],
            PROPERTIES,
            &[404],
        )?;
        if response.status() == 404 {
            return Ok(None);
        }
        if response.status() != 207 {
            return Err(status_error("PROPFIND", response.status().as_u16()));
        }
        let xml = response
            .body_mut()
            .read_to_string()
            .map_err(|e| request_error("PROPFIND", e))?;
        let entries = parse_listing(url, &xml)?;
        ensure!(
            entries
                .iter()
                .any(|entry| entry.name.is_empty() && entry.collection),
            "WebDAV response is missing the requested collection"
        );
        Ok(Some(entries))
    }

    fn make_collection(&self, url: &Url) -> Result<()> {
        let response = self.request("MKCOL", url, &[], &[], &[405, 409])?;
        if response.status() == 409 {
            let parent = url.join("../")?;
            ensure!(parent != *url, "could not create WebDAV collection");
            self.make_collection(&parent)?;
            self.request("MKCOL", url, &[], &[], &[405])?;
        }
        Ok(())
    }

    fn entries(&self, directory: &str) -> Result<Vec<Entry>> {
        if let Some(entries) = self.cache.lock().unwrap().listings.get(directory) {
            return Ok(entries.clone());
        }
        let listing = self.propfind(&self.url(directory, true))?;
        ensure!(
            listing.is_some() || !directory.is_empty(),
            "WebDAV sync group folder not found"
        );
        let entries = listing.unwrap_or_default();
        let current: HashMap<_, _> = entries
            .iter()
            .filter_map(|entry| entry.etag.as_ref().map(|tag| (entry.name.as_str(), tag)))
            .collect();
        let mut cache = self.cache.lock().unwrap();
        cache.files.retain(|path, (tag, _)| {
            path.rsplit_once('/').is_none_or(|(parent, name)| {
                parent != directory
                    || current
                        .get(name)
                        .is_some_and(|current_tag| *current_tag == tag)
            })
        });
        cache.listings.insert(directory.to_owned(), entries.clone());
        Ok(entries)
    }

    fn invalidate(&mut self, path: &str) {
        let cache = self.cache.get_mut().unwrap();
        cache.files.remove(path);
        cache.listings.remove("");
        let mut path = path;
        while let Some((parent, _)) = path.rsplit_once('/') {
            cache.listings.remove(parent);
            path = parent;
        }
    }
}

impl Store for WebDavStore {
    fn list(&self, prefix: &str) -> Result<Vec<String>> {
        self.entries("")?;
        let mut paths = Vec::new();
        for top in ["epochs", "invites", "keys", "devices"] {
            let start = format!("{top}/");
            if !start.starts_with(prefix) && !prefix.starts_with(&start) {
                continue;
            }
            for entry in self.entries(top)? {
                let path = format!("{top}/{}", entry.name);
                if !entry.collection && path.starts_with(prefix) && folder::recognized(&path) {
                    paths.push(path);
                } else if entry.collection
                    && ((top == "devices" && folder::id(&entry.name, 64))
                        || (top == "keys" && folder::number(&entry.name).is_some()))
                    && (prefix.starts_with(&format!("{path}/"))
                        || format!("{path}/").starts_with(prefix))
                {
                    for child in self.entries(&path)? {
                        let path = format!("{path}/{}", child.name);
                        if !child.collection
                            && path.starts_with(prefix)
                            && folder::recognized(&path)
                        {
                            paths.push(path);
                        }
                    }
                }
            }
        }
        paths.sort_unstable();
        paths.dedup();
        Ok(paths)
    }

    fn get(&self, path: &str) -> Result<Option<Vec<u8>>> {
        if !folder::recognized(path) {
            return Ok(None);
        }
        let (parent, name) = path.rsplit_once('/').unwrap();
        let entries = self.entries(parent)?;
        {
            let cache = self.cache.lock().unwrap();
            if let Some((tag, bytes)) = cache.files.get(path)
                && entries.iter().any(|entry| {
                    entry.name == name && !entry.collection && entry.etag.as_ref() == Some(tag)
                })
            {
                return Ok(Some(bytes.clone()));
            }
        }
        let mut response = self.request("GET", &self.url(path, false), &[], &[], &[404])?;
        if response.status() == 404 {
            self.cache.lock().unwrap().files.remove(path);
            return Ok(None);
        }
        if response.status() != 200 {
            return Err(status_error("GET", response.status().as_u16()));
        }
        let etag = response
            .headers()
            .get("ETag")
            .and_then(|tag| tag.to_str().ok())
            // A weak validator can match representations with different stored bytes.
            .filter(|tag| tag.len() >= 2 && tag.starts_with('"') && tag.ends_with('"'))
            .map(str::to_owned);
        // Snapshots can outgrow ureq's 10 MiB default. Read the body before
        // taking the cache lock so other calls are not blocked on the network.
        let bytes = response
            .body_mut()
            .with_config()
            .limit(MAX_FILE_BYTES)
            .read_to_vec()
            .map_err(|e| request_error("GET", e))?;
        let mut cache = self.cache.lock().unwrap();
        if let Some(tag) = etag {
            cache.files.insert(path.to_owned(), (tag, bytes.clone()));
        } else {
            cache.files.remove(path);
        }
        Ok(Some(bytes))
    }

    fn put(&mut self, path: &str, bytes: Vec<u8>) -> Result<()> {
        ensure!(folder::recognized(path), "invalid sync path");
        let (parent, _) = path.rsplit_once('/').unwrap();
        if !self
            .entries(parent)?
            .iter()
            .any(|entry| entry.name.is_empty() && entry.collection)
        {
            self.make_collection(&self.url(parent, true))?;
        }
        let temporary = self.url(&format!("{parent}/.{}.tmp", uuid::Uuid::new_v4()), false);
        let target = self.url(path, false);
        let result = self
            .request(
                "PUT",
                &temporary,
                &[("Content-Type", "application/octet-stream")],
                &bytes,
                &[],
            )
            .and_then(|_| {
                self.request(
                    "MOVE",
                    &temporary,
                    &[("Destination", target.as_str()), ("Overwrite", "T")],
                    &[],
                    &[],
                )
            });
        if result.is_err() {
            let _ = self.request("DELETE", &temporary, &[], &[], &[404]);
        }
        self.invalidate(path);
        result.map(|_| ())
    }

    fn delete(&mut self, path: &str) -> Result<()> {
        if folder::recognized(path) {
            let result = self.request("DELETE", &self.url(path, false), &[], &[], &[404]);
            self.invalidate(path);
            result?;
        }
        Ok(())
    }

    fn modified(&self, path: &str) -> Result<Option<SystemTime>> {
        if !folder::recognized(path) {
            return Ok(None);
        }
        let (parent, name) = path.rsplit_once('/').unwrap();
        Ok(self
            .entries(parent)?
            .into_iter()
            .find(|entry| entry.name == name && !entry.collection)
            .and_then(|entry| entry.modified))
    }
}

#[cfg(test)]
#[path = "webdav_tests.rs"]
mod tests;
