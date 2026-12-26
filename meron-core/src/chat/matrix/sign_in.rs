//! Signing in: which server, then a password or the server's own web page, and
//! then the recovery key, for messages from before and for others to trust this
//! device.

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use url::Url;

use super::crypto::Vault;
use super::http::{Client, escaped, found, path, refused};
use super::room::write;
use super::{NEW_KEY, ONE, SESSION, Session, Shared};
use crate::chat::adapter::{AuthInput, AuthStep, ChangeBatch};
use crate::chat::model::{ActorPatch, Change};

/// What a [`AuthStep::Code`] for the recovery key says.
const RECOVERY: &str = "recovery";
/// Where the server's page leads back to if nothing here can listen: the
/// address has what is needed in it.
const NOWHERE: &str = "http://127.0.0.1:9/";
const LISTEN_FOR: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct Progress {
    server: Option<Server>,
    username: String,
    page: Option<Page>,
    /// Signed in, but for the recovery key.
    vault: Option<Vault>,
}

struct Server {
    client: Client,
    /// Whether it takes a password.
    password: bool,
    /// Whether it has a page to sign in on.
    page: bool,
    /// Whether it would rather have people use that.
    page_first: bool,
}

/// A web page somebody is signing in on.
struct Page {
    url: String,
    /// Has the token once they are done.
    token: Option<oneshot::Receiver<String>>,
    listener: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Page {
    fn drop(&mut self) {
        if let Some(listener) = &self.listener {
            listener.abort();
        }
    }
}

/// A server's name and, from a full Matrix ID, the user's there.
fn parse_server(typed: &str) -> (String, String) {
    let typed = typed.trim().trim_end_matches('/');
    if let Some((user, server)) = typed.strip_prefix('@').and_then(|id| id.split_once(':')) {
        return (server.into(), user.into());
    }
    (typed.into(), String::new())
}

/// Whether nobody on the way can listen in.
fn is_private(url: &Url) -> bool {
    match url.host() {
        _ if url.scheme() == "https" => true,
        Some(url::Host::Domain(name)) => name == "localhost",
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

impl Shared {
    pub(super) async fn sign_in(&self, input: AuthInput) -> Result<AuthStep> {
        let mut progress = self.signing_in.lock().await;
        match input {
            AuthInput::Start => {
                *progress = Progress::default();
                Ok(AuthStep::Server)
            }
            AuthInput::Server(typed) => {
                let (name, username) = parse_server(&typed);
                let Some(server) = self.find_server(&name).await? else {
                    return Ok(AuthStep::Server);
                };
                let (password, page) = (server.password, server.page);
                let page_first = server.page_first;
                *progress = Progress {
                    server: Some(server),
                    username,
                    ..Progress::default()
                };
                if page && (page_first || !password) {
                    return self.open_page(&mut progress).await;
                }
                if !password {
                    bail!("This server has no way to sign in that Meron knows");
                }
                Ok(match progress.username.is_empty() {
                    true => AuthStep::Username { browser: page },
                    false => progress.ask_password(),
                })
            }
            AuthInput::Username(typed) => {
                // The server is settled, so only the name is of use.
                let (server, user) = parse_server(&typed);
                progress.username = if user.is_empty() { server } else { user };
                if progress.username.is_empty() {
                    return Ok(AuthStep::Username {
                        browser: progress.has_page(),
                    });
                }
                Ok(progress.ask_password())
            }
            AuthInput::Password(password) => {
                let user = json!({ "type": "m.id.user", "user": progress.username });
                let how = json!({
                    "type": "m.login.password", "identifier": user, "password": password,
                });
                match self.log_in(&mut progress, how).await {
                    Err(err) if refused(&err).is_some_and(|r| r.code == "M_FORBIDDEN") => {
                        Ok(progress.ask_password())
                    }
                    step => step,
                }
            }
            AuthInput::Browser => self.open_page(&mut progress).await,
            AuthInput::Poll => {
                let page = progress.page.as_mut().context("no page is open")?;
                let url = page.url.clone();
                match page.token.as_mut().map(|token| token.try_recv()) {
                    Some(Ok(token)) => self.use_token(&mut progress, &token).await,
                    // Still at it, or the address has to be pasted.
                    _ => Ok(AuthStep::Browser { url }),
                }
            }
            AuthInput::Callback(typed) => {
                let page = progress.page.as_ref().context("no page is open")?;
                match token_in(typed.trim()) {
                    Some(token) => self.use_token(&mut progress, &token).await,
                    None => Ok(AuthStep::Browser {
                        url: page.url.clone(),
                    }),
                }
            }
            AuthInput::Code(typed) => self.recover_with(&mut progress, &typed).await,
            _ => bail!("Matrix didn't ask for that"),
        }
    }

    /// `None` if there is no homeserver by that name.
    async fn find_server(&self, name: &str) -> Result<Option<Server>> {
        let typed_url = name.starts_with("https://") || name.starts_with("http://");
        let url = match typed_url {
            true => name.to_string(),
            false => format!("https://{name}"),
        };
        let Ok(url) = Url::parse(&url) else {
            return Ok(None);
        };
        if name.is_empty() || !url.has_host() {
            return Ok(None);
        }
        if !is_private(&url) {
            bail!("Meron only signs in over an encrypted connection (https)");
        }
        let client = |base: &str| Client {
            network: self.network.clone(),
            base: base.trim_end_matches('/').into(),
            token: None,
        };
        let mut base = url.to_string();
        // The name in people's IDs may only point to the server. Without a
        // pointer, or a page there at all, it is the server itself.
        if let Ok(pointer) = client(&base).get("/.well-known/matrix/client").await
            && let Some(to) = pointer["m.homeserver"]["base_url"].as_str()
        {
            let to = Url::parse(to).context("the server gives an address that isn't one")?;
            if !is_private(&to) {
                bail!("The server gives an address without encryption");
            }
            base = to.to_string();
        }
        let client = client(&base);
        let answer = match client.get(&path(&["login"])).await {
            Ok(answer) => answer,
            // Something else lives there.
            Err(err) if refused(&err).is_some_and(|r| r.is_missing() || r.code.is_empty()) => {
                return Ok(None);
            }
            Err(err) => return Err(err.context(format!("Can't reach {name}"))),
        };
        let flows = answer["flows"].as_array().cloned().unwrap_or_default();
        let flow = |kind: &str| flows.iter().find(|flow| flow["type"] == kind);
        let page = flow("m.login.sso");
        Ok(Some(Server {
            password: flow("m.login.password").is_some(),
            page: page.is_some(),
            page_first: page.is_some_and(|page| {
                page["oauth_aware_preferred"] == true
                    || page["org.matrix.msc3824.delegated_oidc_compatibility"] == true
            }),
            client,
        }))
    }

    async fn open_page(&self, progress: &mut Progress) -> Result<AuthStep> {
        let server = progress.server.as_ref().context("no server was chosen")?;
        if !server.page {
            bail!("This server has no page to sign in on");
        }
        // Somebody else's page can't guess this, and sign the user in to an
        // account that isn't theirs.
        let secret = uuid::Uuid::new_v4().simple().to_string();
        let (back, token, listener) = match TcpListener::bind("127.0.0.1:0").await {
            Ok(listener) => {
                let port = listener.local_addr()?.port();
                let (sender, token) = oneshot::channel();
                let task = tokio::spawn(listen(listener, secret.clone(), sender));
                let back = format!("http://127.0.0.1:{port}/{secret}");
                (back, Some(token), Some(task))
            }
            Err(_) => (NOWHERE.to_string(), None, None),
        };
        let to = path(&["login", "sso", "redirect"]);
        let url = format!("{}{to}?redirectUrl={}", server.client.base, escaped(&back));
        progress.page = Some(Page {
            url: url.clone(),
            token,
            listener,
        });
        Ok(AuthStep::Browser { url })
    }

    async fn use_token(&self, progress: &mut Progress, token: &str) -> Result<AuthStep> {
        let how = json!({ "type": "m.login.token", "token": token });
        self.log_in(progress, how).await
    }

    async fn log_in(&self, progress: &mut Progress, mut how: Value) -> Result<AuthStep> {
        let server = progress.server.as_ref().context("no server was chosen")?;
        how["initial_device_display_name"] = json!("Meron");
        let answer = server.client.post(&path(&["login"]), &how).await?;
        let text = |key: &str| {
            let value = answer[key].as_str().filter(|value| !value.is_empty());
            let value = value.map(str::to_string);
            value.with_context(|| format!("the server gave no {key}"))
        };
        let session = Session {
            user: text("user_id")?,
            device: text("device_id")?,
            token: text("access_token")?,
            // A server may send its users on to another.
            base: match answer["well_known"]["m.homeserver"]["base_url"].as_str() {
                Some(to) if Url::parse(to).is_ok_and(|to| is_private(&to)) => {
                    to.trim_end_matches('/').into()
                }
                _ => server.client.base.clone(),
            },
        };
        progress.page = None;
        // From here on giving up ends the session.
        self.store
            .write_private(&[write(SESSION, ONE, Some(&session))?])?;
        *self.crypto.lock().await = None;
        let (session, client) = self.client()?;
        progress.vault = Vault::find(&client, &session.user).await?;
        match progress.vault {
            Some(_) => Ok(ask_recovery()),
            None => self.signed_in().await,
        }
    }

    async fn recover_with(&self, progress: &mut Progress, typed: &str) -> Result<AuthStep> {
        let vault = progress.vault.as_ref().context("no key was asked for")?;
        if !typed.trim().is_empty() {
            let Some(key) = vault.open(typed).await? else {
                return Ok(ask_recovery());
            };
            let (session, client) = self.client()?;
            self.unlock(&session, &client, vault, &key).await?;
            // An account that was here before has messages waiting for it.
            self.store
                .write_private(&[write(SESSION, NEW_KEY, Some(&true))?])?;
        }
        // Until then it can be tried again.
        let done = self.signed_in().await?;
        progress.vault = None;
        Ok(done)
    }

    async fn signed_in(&self) -> Result<AuthStep> {
        let (session, client) = self.client()?;
        let from = path(&["profile", &session.user, "displayname"]);
        let profile = found(client.get(&from).await)?.unwrap_or(Value::Null);
        let name = profile["displayname"].as_str().unwrap_or_default();
        let name = if name.is_empty() { &session.user } else { name };
        let me = Change::Actor(ActorPatch {
            name: Some(name.into()),
            username: Some(session.user.clone()),
            is_self: Some(true),
            ..ActorPatch::new(&*session.user)
        });
        let generation = self.store.begin_run()?;
        self.store.commit(generation, ChangeBatch::new(vec![me]))?;
        Ok(AuthStep::Done {
            remote_id: session.user.clone(),
            name: name.into(),
        })
    }
}

impl Progress {
    fn has_page(&self) -> bool {
        self.server.as_ref().is_some_and(|server| server.page)
    }

    fn ask_password(&self) -> AuthStep {
        AuthStep::Password {
            hint: String::new(),
            browser: self.has_page(),
        }
    }
}

fn ask_recovery() -> AuthStep {
    AuthStep::Code {
        hint: RECOVERY.into(),
        resend_after: None,
    }
}

/// The token in the address the page led back to.
fn token_in(address: &str) -> Option<String> {
    let url = Url::parse(address).ok()?;
    let mut query = url.query_pairs();
    let token = query.find(|(key, _)| key == "loginToken")?.1;
    (!token.is_empty()).then(|| token.into_owned())
}

/// Wait for the browser to come back.
async fn listen(listener: TcpListener, secret: String, sender: oneshot::Sender<String>) {
    loop {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        // Something else may knock, and not say what it wants.
        let request = tokio::time::timeout(LISTEN_FOR, read_path(&mut stream)).await;
        let target = request.ok().flatten().unwrap_or_default();
        let ours = target.trim_start_matches('/').starts_with(&secret);
        let token = token_in(&format!("http://127.0.0.1{target}")).filter(|_| ours);
        let (status, words) = match token {
            Some(_) => ("200 OK", "You are signed in. You can close this page."),
            None => ("404 Not Found", "There is nothing here."),
        };
        let page = format!("<!doctype html><meta charset=\"utf-8\"><title>Meron</title><p>{words}");
        let answer = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
             Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
             Connection: close\r\n\r\n{page}",
            page.len()
        );
        let _ = tokio::time::timeout(LISTEN_FOR, stream.write_all(answer.as_bytes())).await;
        if let Some(token) = token {
            let _ = sender.send(token);
            return;
        }
    }
}

/// What a browser asks for: the second word of its first line.
async fn read_path(stream: &mut TcpStream) -> Option<String> {
    let mut request = Vec::new();
    let mut piece = [0; 1024];
    while !request.windows(4).any(|end| end == b"\r\n\r\n") {
        let read = stream.read(&mut piece).await.ok()?;
        if read == 0 || request.len() > 64 << 10 {
            return None;
        }
        request.extend_from_slice(&piece[..read]);
    }
    let request = String::from_utf8_lossy(&request);
    Some(request.split_whitespace().nth(1)?.to_string())
}
