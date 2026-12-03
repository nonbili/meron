use super::*;
use crate::{
    engine::{Engine as CoreEngine, EngineHost},
    imap,
    secrets::Secrets,
    store,
    sync::{
        InvitePayload, Platform, StoreLocation, SyncCommand, SyncReply, SyncService, SyncTarget,
        WebDavCredentials,
    },
};
use rusqlite::Connection;
use serde_json::json;
use std::{
    collections::BTreeSet,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::UNIX_EPOCH,
};

const BASE: &str = "/remote.php/dav/files/demo%20user/";
const USER: &str = "example-user";
const PASSWORD: &str = "fictional-webdav-app-password";
const NEW_PASSWORD: &str = "fictional-rotated-webdav-app-password";
const DATE: &str = "Wed, 27 Sep 2023 11:54:01 GMT";
const GROUP: &str = "00000000000000000000000000000000";

#[test]
fn nextcloud_listing_resolves_prefix_and_escaped_hrefs() -> Result<()> {
    let url =
        Url::parse("https://cloud.example.test/remote.php/dav/files/demo%20user/meron-sync/")?;
    let entries = parse_listing(
        &url,
        r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns">
 <d:response><d:href>/remote.php/dav/files/demo%20user/meron-sync/</d:href>
  <d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
 </d:response>
 <d:response><d:href>https://cloud.example.test/remote.php/dav/files/demo%20user/meron-sync/spaced%20%26%20%E6%96%87.bin</d:href>
  <d:propstat><d:prop><d:resourcetype/><d:getetag>&quot;nextcloud&quot;</d:getetag><d:getlastmodified>Wed, 27 Sep 2023 11:54:01 GMT</d:getlastmodified></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  <d:propstat><d:prop><oc:fileid/></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>
 </d:response>
 <d:response><d:href>https://other.example.test/remote.php/dav/files/demo%20user/meron-sync/outside.bin</d:href>
  <d:propstat><d:prop><d:resourcetype/></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
 </d:response>
</d:multistatus>"#,
    )?;
    assert_eq!(entries.len(), 2);
    assert!(entries[0].name.is_empty() && entries[0].collection);
    assert_eq!(entries[1].name, "spaced & 文.bin");
    assert_eq!(entries[1].etag.as_deref(), Some("\"nextcloud\""));
    assert_eq!(
        entries[1].modified,
        Some(UNIX_EPOCH + Duration::from_secs(1_695_815_641))
    );
    Ok(())
}

#[test]
fn apache_listing_handles_relative_hrefs_and_missing_properties() -> Result<()> {
    let url = Url::parse("https://dav.example.test/shared/%73ync/")?;
    let entries = parse_listing(
        &url,
        r#"<?xml version="1.0" encoding="utf-8"?>
<D:multistatus xmlns:D="DAV:">
 <D:response xmlns:lp1="DAV:"><D:href>/shared/sync</D:href>
  <D:propstat><D:prop><lp1:resourcetype><D:collection/></lp1:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>
 </D:response>
 <D:response xmlns:lp1="DAV:"><D:href>./seg%2D1.bin</D:href>
  <D:propstat><D:prop><lp1:resourcetype/><lp1:getetag>W/"apache"</lp1:getetag></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>
  <D:propstat><D:prop><lp1:getlastmodified/></D:prop><D:status>HTTP/1.1 404 Not Found</D:status></D:propstat>
 </D:response>
 <D:response><D:href>nested%2Fseg-2.bin</D:href>
  <D:propstat><D:prop><D:resourcetype/></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>
 </D:response>
 <D:response><D:href>/shared/sync/child/grandchild</D:href>
  <D:propstat><D:prop><D:resourcetype/></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>
 </D:response>
</D:multistatus>"#,
    )?;
    assert_eq!(entries.len(), 2);
    assert!(entries[0].collection);
    assert_eq!(entries[1].name, "seg-1.bin");
    assert_eq!(entries[1].etag.as_deref(), Some("W/\"apache\""));
    assert!(entries[1].modified.is_none());
    Ok(())
}

#[derive(Clone, Copy)]
enum Fault {
    Drop,
    Unavailable,
}

struct File {
    bytes: Vec<u8>,
    etag: String,
}

struct ServerState {
    password: String,
    collections: BTreeSet<String>,
    files: HashMap<String, File>,
    gets: usize,
    next_etag: usize,
    fault: Option<(&'static str, Fault)>,
}

struct Server {
    url: String,
    state: Arc<Mutex<ServerState>>,
    stopped: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Server {
    fn start() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").context("bind WebDAV test server")?;
        listener.set_nonblocking(true)?;
        let url = format!("http://{}{BASE}", listener.local_addr()?);
        let state = Arc::new(Mutex::new(ServerState {
            password: PASSWORD.into(),
            collections: [BASE.trim_end_matches('/').to_string()].into(),
            files: HashMap::new(),
            gets: 0,
            next_etag: 0,
            fault: None,
        }));
        let stopped = Arc::new(AtomicBool::new(false));
        let worker = {
            let state = state.clone();
            let stopped = stopped.clone();
            thread::spawn(move || {
                while !stopped.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            // BSD sockets inherit non-blocking mode from the listener.
                            stream.set_nonblocking(false).unwrap();
                            stream
                                .set_read_timeout(Some(Duration::from_secs(2)))
                                .unwrap();
                            stream
                                .set_write_timeout(Some(Duration::from_secs(2)))
                                .unwrap();
                            let _ = serve(&mut stream, &state);
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(1));
                        }
                        Err(error) => panic!("WebDAV test accept: {error}"),
                    }
                }
            })
        };
        Ok(Self {
            url,
            state,
            stopped,
            worker: Some(worker),
        })
    }

    fn credentials(&self, password: &str) -> SyncTarget {
        SyncTarget::Webdav(WebDavCredentials {
            url: self.url.clone(),
            username: USER.into(),
            password: password.into(),
            proxy: ProxyMode::Global,
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        self.worker.take().unwrap().join().unwrap();
    }
}

fn reply(
    stream: &mut TcpStream,
    status: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    )?;
    for (name, value) in headers {
        write!(stream, "{name}: {value}\r\n")?;
    }
    stream.write_all(b"\r\n")?;
    stream.write_all(body)?;
    Ok(())
}

fn resource(href: &str, file: Option<&File>) -> String {
    let properties = match file {
        Some(file) => format!(
            "<d:resourcetype/><d:getetag>{}</d:getetag><d:getlastmodified>{DATE}</d:getlastmodified>",
            file.etag,
        ),
        None => "<d:resourcetype><d:collection/></d:resourcetype>".into(),
    };
    format!(
        "<d:response><d:href>{href}</d:href><d:propstat><d:prop>{properties}</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
    )
}

fn serve(stream: &mut TcpStream, state: &Mutex<ServerState>) -> Result<()> {
    let mut reader = BufReader::new(&mut *stream);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let mut request = first.split_whitespace();
    let method = request.next().context("method")?;
    let path = request.next().context("path")?.trim_end_matches('/');
    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        if line.trim().is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').context("header")?;
        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
    }
    let length = headers
        .get("content-length")
        .map_or(Ok(0), |v| v.parse::<usize>())?;
    let mut bytes = vec![0; length];
    reader.read_exact(&mut bytes)?;
    let mut state = state.lock().unwrap();
    let expected = format!(
        "Basic {}",
        STANDARD.encode(format!("{USER}:{}", state.password))
    );
    if headers.get("authorization") != Some(&expected) {
        return reply(stream, "401 Unauthorized", &[], b"");
    }
    if state.fault.is_some_and(|(target, _)| target == method) {
        return match state.fault.unwrap().1 {
            Fault::Drop => Ok(()),
            Fault::Unavailable => reply(stream, "503 Service Unavailable", &[], b""),
        };
    }
    let parent = path.rsplit_once('/').unwrap().0;
    let status = match method {
        "PROPFIND" if headers.get("depth").is_none_or(|v| v != "1") => "400 Bad Request",
        "PROPFIND" if state.collections.contains(path) => {
            let mut xml = String::from(r#"<d:multistatus xmlns:d="DAV:">"#);
            xml.push_str(&resource(&format!("{path}/"), None));
            for child in &state.collections {
                if child
                    .rsplit_once('/')
                    .is_some_and(|(parent, _)| parent == path)
                {
                    xml.push_str(&resource(&format!("{child}/"), None));
                }
            }
            for (child, file) in &state.files {
                if child
                    .rsplit_once('/')
                    .is_some_and(|(parent, _)| parent == path)
                {
                    xml.push_str(&resource(child, Some(file)));
                }
            }
            xml.push_str("</d:multistatus>");
            return reply(
                stream,
                "207 Multi-Status",
                &[("Content-Type", "application/xml")],
                xml.as_bytes(),
            );
        }
        "GET" if state.files.contains_key(path) => {
            state.gets += 1;
            let file = &state.files[path];
            if headers.get("if-none-match") == Some(&file.etag) {
                return reply(stream, "304 Not Modified", &[], b"");
            }
            return reply(stream, "200 OK", &[("ETag", &file.etag)], &file.bytes);
        }
        "MKCOL" if state.collections.contains(path) => "405 Method Not Allowed",
        "MKCOL" if state.collections.contains(parent) => {
            state.collections.insert(path.into());
            "201 Created"
        }
        "PUT" if state.collections.contains(parent) => {
            state.next_etag += 1;
            let etag = format!("\"fixture-{}\"", state.next_etag);
            state.files.insert(path.into(), File { bytes, etag });
            "201 Created"
        }
        "MOVE" if headers.get("overwrite").is_some_and(|v| v == "T") => {
            let destination = Url::parse(headers.get("destination").context("destination")?)?;
            let parent = destination.path().rsplit_once('/').unwrap().0;
            if !state.collections.contains(parent) {
                "409 Conflict"
            } else if let Some(file) = state.files.remove(path) {
                state.files.insert(destination.path().into(), file);
                "201 Created"
            } else {
                "404 Not Found"
            }
        }
        "DELETE" if state.files.remove(path).is_some() => "204 No Content",
        "MKCOL" | "PUT" => "409 Conflict",
        _ => "404 Not Found",
    };
    reply(stream, status, &[], b"")
}

#[test]
fn direct_proxy_mode_ignores_the_app_and_environment_proxies() -> Result<()> {
    assert_eq!(ProxyMode::Direct.route(), None);
    let mut store = WebDavStore::open(
        "https://dav.example.test/",
        USER,
        PASSWORD,
        GROUP,
        ProxyMode::Direct,
    )?;
    assert!(store.agent.config().proxy().is_none());
    store.set_proxy(ProxyMode::Global)?;
    assert_eq!(store.applied.0, ProxyMode::Global);
    store.set_proxy(ProxyMode::Direct)?;
    store.begin()?;
    assert!(store.agent.config().proxy().is_none());
    assert_eq!(
        serde_json::from_str::<ProxyMode>(r#""direct""#).unwrap(),
        ProxyMode::Direct
    );
    assert_eq!(ProxyMode::default(), ProxyMode::Global);
    Ok(())
}

#[test]
fn store_reuses_etags_and_retries_atomic_writes() -> Result<()> {
    let server = Server::start()?;
    let mut writer = WebDavStore::open(&server.url, USER, PASSWORD, GROUP, ProxyMode::Global)?;
    writer.validate(true)?;
    let mut reader = WebDavStore::open(&server.url, USER, PASSWORD, GROUP, ProxyMode::Global)?;
    let path = format!("devices/{}/device.bin", "a".repeat(64));
    writer.put(&path, b"first".to_vec())?;
    assert_eq!(reader.list("devices/")?, [path.as_str()]);
    assert_eq!(
        reader.get_with_hash(&path)?.unwrap().1,
        super::super::crypto::hash(b"first")
    );
    assert!(reader.modified(&path)?.is_some());
    let gets = server.state.lock().unwrap().gets;
    reader.begin()?;
    reader.list("devices/")?;
    assert_eq!(reader.get(&path)?.as_deref(), Some(b"first".as_slice()));
    assert_eq!(server.state.lock().unwrap().gets, gets);

    server.state.lock().unwrap().fault = Some(("MOVE", Fault::Unavailable));
    assert!(writer.put(&path, b"second".to_vec()).is_err());
    assert!(
        server
            .state
            .lock()
            .unwrap()
            .files
            .keys()
            .all(|path| !path.ends_with(".tmp"))
    );
    reader.begin()?;
    reader.list("devices/")?;
    assert_eq!(reader.get(&path)?.as_deref(), Some(b"first".as_slice()));

    server.state.lock().unwrap().fault = None;
    writer.put(&path, b"second".to_vec())?;
    reader.begin()?;
    reader.list("devices/")?;
    assert_eq!(reader.get(&path)?.as_deref(), Some(b"second".as_slice()));
    assert_eq!(server.state.lock().unwrap().gets, gets + 1);
    writer.delete(&path)?;
    reader.begin()?;
    assert!(reader.list("devices/")?.is_empty());
    assert!(reader.get(&path)?.is_none());
    Ok(())
}

/// Secrets live in the map; `keychain: false` models a mobile host that keeps them in the DB.
struct Host(Arc<Mutex<HashMap<String, Secrets>>>, bool);

impl EngineHost for Host {
    fn open_db(&self) -> Result<Connection> {
        store::open_at(":memory:")
    }

    fn apply_secret(&self, _: &Connection, _: &str, _: &mut imap::Creds) {}

    fn store_secret(&self, _: &Connection, id: &str, secret: &Secrets) -> Result<()> {
        self.0.lock().unwrap().insert(id.into(), secret.clone());
        Ok(())
    }

    fn uses_keychain(&self) -> bool {
        self.1
    }

    fn load_sync_secret(&self, _: &Connection, id: &str) -> Result<Secrets> {
        Ok(self.0.lock().unwrap().get(id).cloned().unwrap_or_default())
    }

    fn delete_secret(&self, _: &Connection, id: &str) -> Result<()> {
        self.0.lock().unwrap().remove(id);
        Ok(())
    }

    fn load_keychain_secret(&self, id: &str) -> Result<Secrets> {
        Ok(self.0.lock().unwrap().get(id).cloned().unwrap_or_default())
    }

    fn replace_keychain_secret(
        &self,
        id: &str,
        expected: &Secrets,
        replacement: &Secrets,
    ) -> Result<bool> {
        let mut keychain = self.0.lock().unwrap();
        if keychain.get(id).cloned().unwrap_or_default() != *expected {
            return Ok(false);
        }
        if replacement.is_empty() {
            keychain.remove(id);
        } else {
            keychain.insert(id.into(), replacement.clone());
        }
        Ok(true)
    }
}

async fn invite(service: &SyncService, include_password: bool) -> Result<super::super::SyncInvite> {
    match service
        .request(SyncCommand::Invite { include_password })
        .await?
    {
        SyncReply::Invite(invite) => Ok(invite),
        _ => panic!("expected an invite"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn services_join_recover_and_remove_over_webdav() -> Result<()> {
    let server = Server::start()?;
    let keychain = Arc::new(Mutex::new(HashMap::new()));
    let first = Arc::new(CoreEngine::new(Box::new(Host(keychain.clone(), true)))?);
    let stored = Arc::new(Mutex::new(HashMap::new()));
    let second = Arc::new(CoreEngine::new(Box::new(Host(stored.clone(), false)))?);
    let third = Arc::new(CoreEngine::new(Box::new(Host(Arc::default(), true)))?);
    let a = SyncService::start(&first, Platform::Desktop);
    let b = SyncService::start(&second, Platform::Mobile);
    b.set_foreground(true);
    let c = SyncService::start(&third, Platform::Desktop);

    let err = a
        .request(SyncCommand::Enable {
            target: server.credentials("incorrect"),
            device_name: "Fixture A".into(),
        })
        .await
        .err()
        .context("expected auth failure")?;
    assert_eq!(ErrorKind::of(&err), ErrorKind::Auth);
    assert!(!a.status().enabled);
    a.request(SyncCommand::Enable {
        target: server.credentials(PASSWORD),
        device_name: "Fixture A".into(),
    })
    .await?;
    assert_eq!(
        serde_json::to_value(a.status())?["transport_kind"],
        "webdav"
    );
    assert!(a.status().last_sync_ms.is_some(), "{:?}", a.status());
    let config: String = first.db.lock().unwrap().query_row(
        "SELECT value FROM meta WHERE key='sync.folder_config'",
        [],
        |row| row.get(0),
    )?;
    assert!(!config.contains(PASSWORD));
    assert!(config.contains(r#""proxy":"global""#), "{config}");
    assert_eq!(a.status().webdav_proxy, Some(ProxyMode::Global));
    a.request(SyncCommand::SetWebDavProxy {
        proxy: ProxyMode::Direct,
    })
    .await?;
    assert_eq!(a.status().webdav_proxy, Some(ProxyMode::Direct));
    assert!(a.status().error_kind.is_none(), "{:?}", a.status());
    let config: String = first.db.lock().unwrap().query_row(
        "SELECT value FROM meta WHERE key='sync.folder_config'",
        [],
        |row| row.get(0),
    )?;
    assert!(config.contains(r#""proxy":"direct""#), "{config}");
    assert!(
        keychain
            .lock()
            .unwrap()
            .values()
            .any(|secret| secret.password == PASSWORD)
    );

    let bare = invite(&a, false).await?;
    assert!(matches!(
        bare.payload.location,
        StoreLocation::WebDav { .. }
    ));
    assert!(InvitePayload::parse(&bare.join_code)?.password.is_none());
    let missing = b
        .request(SyncCommand::Join {
            target: None,
            device_name: "Fixture B".into(),
            payload: InvitePayload::parse(&bare.join_code)?,
        })
        .await;
    assert!(missing.is_err());
    b.request(SyncCommand::Join {
        target: Some(server.credentials(PASSWORD)),
        device_name: "Fixture B".into(),
        payload: bare.payload,
    })
    .await?;
    a.request(SyncCommand::Now).await?;
    b.request(SyncCommand::Now).await?;
    assert!(!b.status().waiting_for_confirmation);
    // Without a keychain the WebDAV password is kept with the other host secrets.
    assert!(
        stored
            .lock()
            .unwrap()
            .values()
            .any(|secret| secret.password == PASSWORD)
    );

    let included = invite(&a, true).await?;
    let included = InvitePayload::parse(&included.join_code)?;
    assert_eq!(included.password.as_deref(), Some(PASSWORD));
    c.request(SyncCommand::Join {
        target: None,
        device_name: "Fixture C".into(),
        payload: included,
    })
    .await?;
    a.request(SyncCommand::Now).await?;
    c.request(SyncCommand::Now).await?;
    assert!(!c.status().waiting_for_confirmation);

    store::setting_set(&first.db.lock().unwrap(), "tasks_enabled", &json!(true))?;
    a.request(SyncCommand::Now).await?;
    server.state.lock().unwrap().fault = Some(("PROPFIND", Fault::Unavailable));
    assert!(b.request(SyncCommand::Now).await.is_err());
    assert_eq!(b.status().error_kind, Some(ErrorKind::Other));
    server.state.lock().unwrap().fault = Some(("PROPFIND", Fault::Drop));
    assert!(b.request(SyncCommand::Now).await.is_err());
    server.state.lock().unwrap().fault = None;
    b.set_foreground(false);
    assert!(b.request(SyncCommand::Now).await.is_err());
    let mut status = b.subscribe();
    b.set_foreground(true);
    tokio::time::timeout(Duration::from_secs(5), async {
        while status.borrow_and_update().error_kind.is_some() {
            status.changed().await?;
        }
        Ok::<_, tokio::sync::watch::error::RecvError>(())
    })
    .await??;
    assert!(b.status().error_kind.is_none());
    assert_eq!(
        store::settings_get(
            &second.db.lock().unwrap(),
            &["mobile.app.tasks_enabled_v1".into()],
        )?["mobile.app.tasks_enabled_v1"],
        true
    );

    a.request(SyncCommand::RemoveDevice {
        device_id: c.status().device_id.unwrap(),
    })
    .await?;
    assert!(c.request(SyncCommand::Now).await.is_err());
    assert!(c.status().removed);
    store::setting_set(&first.db.lock().unwrap(), "tasks_enabled", &json!(false))?;
    a.request(SyncCommand::Now).await?;
    b.request(SyncCommand::Now).await?;
    assert_eq!(
        store::settings_get(
            &second.db.lock().unwrap(),
            &["mobile.app.tasks_enabled_v1".into()],
        )?["mobile.app.tasks_enabled_v1"],
        false
    );

    server.state.lock().unwrap().password = NEW_PASSWORD.into();
    assert!(a.request(SyncCommand::Now).await.is_err());
    assert_eq!(a.status().error_kind, Some(ErrorKind::Auth));
    a.request(SyncCommand::UpdateWebDavPassword {
        password: NEW_PASSWORD.into(),
    })
    .await?;
    assert!(a.status().error_kind.is_none());
    assert_eq!(
        invite(&a, true).await?.payload.password.as_deref(),
        Some(NEW_PASSWORD)
    );
    for file in server.state.lock().unwrap().files.values() {
        let text = String::from_utf8_lossy(&file.bytes);
        assert!(!text.contains(PASSWORD) && !text.contains(NEW_PASSWORD));
    }
    a.request(SyncCommand::Disable).await?;
    assert!(keychain.lock().unwrap().is_empty());
    Ok(())
}
