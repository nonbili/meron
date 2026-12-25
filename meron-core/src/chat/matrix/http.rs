//! Talking to a homeserver.

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use ruma::api::auth_scheme::{AccessToken, SendAccessToken};
use ruma::api::path_builder::VersionHistory;
use ruma::api::{
    IncomingResponseExt, MatrixVersion, OutgoingRequest, OutgoingRequestExt, SupportedVersions,
};
use serde_json::Value;
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use ureq::http;

/// How long an answer may take that the server doesn't have to wait for.
const PATIENCE: Duration = Duration::from_secs(60);
const CONNECT: Duration = Duration::from_secs(20);
/// More than any answer has. A first sync of a busy account is large.
const LARGEST_ANSWER: u64 = 1 << 30;

#[derive(Debug, Clone)]
pub(super) enum Body {
    None,
    Json(Vec<u8>),
    /// A file, and its type.
    File(PathBuf, String),
}

#[derive(Clone)]
pub(super) struct Request {
    pub method: &'static str,
    pub url: String,
    pub token: Option<String>,
    pub body: Body,
    pub patience: Duration,
}

pub(super) struct Answer {
    pub status: u16,
    pub body: Vec<u8>,
}

/// The way to servers, which tests replace.
#[async_trait]
pub(super) trait Network: Send + Sync + 'static {
    /// Fails only when there is no answer.
    async fn call(&self, request: Request) -> Result<Answer>;
    /// Save the answer to a file of no more than `most` bytes. The body is only
    /// of an answer that isn't the file.
    async fn fetch(&self, request: Request, to: &Path, most: u64) -> Result<Answer>;
}

/// The real one.
pub(super) struct Internet;

impl Internet {
    fn send(request: &Request) -> Result<http::Response<ureq::Body>> {
        let mut builder = http::Request::builder()
            .method(request.method)
            .uri(&request.url);
        if let Some(token) = &request.token {
            builder = builder.header("Authorization", format!("Bearer {token}"));
        }
        let agent = crate::proxy::agent()?;
        macro_rules! run {
            ($body:expr) => {{
                let request = agent
                    .configure_request(builder.body($body)?)
                    .http_status_as_error(false)
                    .timeout_connect(Some(CONNECT))
                    .timeout_global(Some(request.patience))
                    .build();
                agent.run(request)
            }};
        }
        let answer = match &request.body {
            Body::None => run!(()),
            Body::Json(json) => {
                builder = builder.header("Content-Type", "application/json");
                run!(&json[..])
            }
            Body::File(path, mime) => {
                let file = std::fs::File::open(path)?;
                builder = builder
                    .header("Content-Type", mime)
                    .header("Content-Length", file.metadata()?.len());
                run!(file)
            }
        };
        Ok(answer?)
    }

    /// On a thread of its own: a pool's threads are waited for when Meron
    /// quits, and a sync takes half a minute.
    async fn on_thread<T: Send + 'static>(
        work: impl FnOnce() -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (sender, answer) = tokio::sync::oneshot::channel();
        std::thread::Builder::new()
            .name("matrix".into())
            .spawn(move || drop(sender.send(work())))?;
        answer.await.context("the request was given up")?
    }
}

#[async_trait]
impl Network for Internet {
    async fn call(&self, request: Request) -> Result<Answer> {
        Self::on_thread(move || {
            let mut answer = Self::send(&request)?;
            let status = answer.status().as_u16();
            let body = answer.body_mut().with_config().limit(LARGEST_ANSWER);
            let body = body.read_to_vec()?;
            Ok(Answer { status, body })
        })
        .await
    }

    async fn fetch(&self, request: Request, to: &Path, most: u64) -> Result<Answer> {
        let to = to.to_path_buf();
        Self::on_thread(move || {
            let mut answer = Self::send(&request)?;
            let status = answer.status().as_u16();
            let body = answer.body_mut().with_config();
            if status >= 300 {
                let body = body.limit(1 << 20).read_to_vec()?;
                return Ok(Answer { status, body });
            }
            // It fails past the limit.
            std::io::copy(
                &mut body.limit(most).reader(),
                &mut std::fs::File::create(&to)?,
            )?;
            Ok(Answer {
                status,
                body: Vec::new(),
            })
        })
        .await
    }
}

/// The server answered with an error.
#[derive(Debug, Clone)]
pub(super) struct Refused {
    pub status: u16,
    pub code: String,
    pub message: String,
    /// In milliseconds.
    pub retry_after: Option<i64>,
}

impl Refused {
    fn new(answer: &Answer) -> Self {
        let body: Value = serde_json::from_slice(&answer.body).unwrap_or_default();
        Self {
            status: answer.status,
            code: body["errcode"].as_str().unwrap_or_default().into(),
            message: body["error"].as_str().unwrap_or_default().into(),
            retry_after: body["retry_after_ms"].as_i64(),
        }
    }

    /// Whether the session is over.
    pub fn is_signed_out(&self) -> bool {
        self.status == 401 && self.code == "M_UNKNOWN_TOKEN"
    }

    /// Whether asking again is no use: not when the server is in trouble, wants
    /// to be left alone, or doesn't know this session.
    pub fn is_final(&self) -> bool {
        self.status < 500 && !matches!(self.status, 401 | 408 | 429)
    }

    /// Whether the server lacks what was asked for, or the way to ask.
    pub fn is_missing(&self) -> bool {
        self.status == 404 || self.code == "M_UNRECOGNIZED"
    }
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (&*self.message, &*self.code) {
            ("", "") => write!(f, "The server answered with error {}", self.status),
            ("", code) => write!(f, "The server answered {code}"),
            (message, _) => f.write_str(message),
        }
    }
}

impl std::error::Error for Refused {}

pub(super) fn refused(err: &anyhow::Error) -> Option<&Refused> {
    err.downcast_ref()
}

/// `None` for what the server doesn't have.
pub(super) fn found<T>(answer: Result<T>) -> Result<Option<T>> {
    match answer {
        Ok(answer) => Ok(Some(answer)),
        Err(err) if refused(&err).is_some_and(Refused::is_missing) => Ok(None),
        Err(err) => Err(err),
    }
}

/// What can stand in a path or a query as it is.
const PLAIN: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

pub(super) fn escaped(part: &str) -> String {
    utf8_percent_encode(part, PLAIN).to_string()
}

/// A path under the client API, of parts that may hold anything.
pub(super) fn path(parts: &[&str]) -> String {
    let parts = parts.iter().map(|part| format!("/{}", escaped(part)));
    format!("/_matrix/client/v3{}", parts.collect::<String>())
}

/// A server, and who is asking.
#[derive(Clone)]
pub(super) struct Client {
    pub network: Arc<dyn Network>,
    /// Without a slash at its end.
    pub base: String,
    pub token: Option<String>,
}

impl Client {
    fn request(&self, method: &'static str, path: &str, body: Body) -> Request {
        Request {
            method,
            url: format!("{}{path}", self.base),
            token: self.token.clone(),
            body,
            patience: PATIENCE,
        }
    }

    async fn answer(&self, request: Request) -> Result<Vec<u8>> {
        let answer = self.network.call(request).await?;
        if !(200..300).contains(&answer.status) {
            return Err(Refused::new(&answer).into());
        }
        Ok(answer.body)
    }

    async fn json(&self, request: Request) -> Result<Value> {
        let body = self.answer(request).await?;
        serde_json::from_slice(&body).context("The server's answer isn't JSON")
    }

    pub async fn get(&self, path: &str) -> Result<Value> {
        self.json(self.request("GET", path, Body::None)).await
    }

    /// The server may take `wait` longer than usual.
    pub async fn wait_for(&self, path: &str, wait: Duration) -> Result<Value> {
        let mut request = self.request("GET", path, Body::None);
        request.patience += wait;
        self.json(request).await
    }

    pub async fn post(&self, path: &str, body: &Value) -> Result<Value> {
        let body = Body::Json(serde_json::to_vec(body)?);
        self.json(self.request("POST", path, body)).await
    }

    pub async fn put(&self, path: &str, body: &Value) -> Result<Value> {
        let body = Body::Json(serde_json::to_vec(body)?);
        self.json(self.request("PUT", path, body)).await
    }

    pub async fn delete(&self, path: &str) -> Result<Value> {
        self.json(self.request("DELETE", path, Body::None)).await
    }

    pub async fn upload(
        &self,
        path: &str,
        file: PathBuf,
        mime: &str,
        patience: Duration,
    ) -> Result<Value> {
        let mut request = self.request("POST", path, Body::File(file, mime.into()));
        request.patience = patience;
        self.json(request).await
    }

    pub async fn fetch(&self, path: &str, to: &Path, most: u64, patience: Duration) -> Result<()> {
        let mut request = self.request("GET", path, Body::None);
        request.patience = patience;
        let answer = self.network.fetch(request, to, most).await?;
        if !(200..300).contains(&answer.status) {
            return Err(Refused::new(&answer).into());
        }
        Ok(())
    }

    /// One of the requests about keys, which the encryption library makes and
    /// reads the answers to.
    pub async fn ask<R>(&self, request: R) -> Result<R::IncomingResponse>
    where
        R: OutgoingRequest<Authentication = AccessToken, PathBuilder = VersionHistory>,
        R::EndpointError: Send + Sync + 'static,
    {
        let token = self.token.as_deref().context("not signed in")?;
        // They have been where they are since then.
        let versions = SupportedVersions {
            versions: [MatrixVersion::V1_1].into(),
            features: Default::default(),
        };
        let request: http::Request<Vec<u8>> = request.try_into_http_request(
            &self.base,
            SendAccessToken::IfRequired(token),
            Cow::Owned(versions),
        )?;
        let method = match request.method().as_str() {
            "GET" => "GET",
            "POST" => "POST",
            "PUT" => "PUT",
            other => bail!("no request here is a {other}"),
        };
        let request = Request {
            method,
            url: request.uri().to_string(),
            token: self.token.clone(),
            body: match method {
                "GET" => Body::None,
                _ => Body::Json(request.into_body()),
            },
            patience: PATIENCE,
        };
        let body = self.answer(request).await?;
        let answer = http::Response::builder().status(200).body(&body[..])?;
        Ok(R::IncomingResponse::try_from_http_response(answer)?)
    }
}
