//! SMTP send path: build a MIME message with `mail-builder` and submit it over
//! `async-smtp` (the chatmail/Delta Chat SMTP stack), reusing the IMAP `Stream`
//! enum for plaintext or implicit-TLS transport.

use anyhow::{Context, Result};
use async_smtp::authentication::{Credentials, Mechanism};
use async_smtp::error::Error as SmtpError;
use async_smtp::{EmailAddress, Envelope, SendableEmail, SmtpClient, SmtpTransport};
use base64::Engine as _;
use mail_builder::MessageBuilder;
use std::time::Duration;
use tokio::io::BufReader;

use crate::imap::{Creds, connect_stream};

/// Cap on each pre-DATA exchange (greeting, STARTTLS, AUTH). async-smtp has no
/// I/O timeouts of its own, so without these a connection that dies mid-command
/// hangs the send forever.
const SMTP_COMMAND_TIMEOUT: Duration = Duration::from_secs(60);
/// Cap on the DATA phase, sized for large attachments on slow uplinks.
const SMTP_DATA_TIMEOUT: Duration = Duration::from_secs(300);

/// The server may already have accepted the message. Automatic retries
/// after this error can send a duplicate.
#[derive(Debug)]
pub struct UnconfirmedDelivery;

impl std::fmt::Display for UnconfirmedDelivery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SMTP delivery could not be confirmed")
    }
}

/// A connection failure or explicit temporary rejection that is safe to retry.
#[derive(Debug)]
pub struct RetryableConnection;

impl std::fmt::Display for RetryableConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SMTP server temporarily unavailable")
    }
}

async fn with_timeout<T>(
    limit: Duration,
    what: &str,
    fut: impl std::future::Future<Output = T>,
) -> Result<T> {
    tokio::time::timeout(limit, fut)
        .await
        .with_context(|| format!("{what} timed out after {}s", limit.as_secs()))
}

/// Verify that the submission server presents a certificate we accept, without
/// authenticating or sending anything. Run when an account is saved, because
/// the IMAP validation next to it cannot speak for a second server that may
/// have a certificate of its own.
///
/// Only certificate failures are reported: an unreachable or fussy submission
/// server is left for the first real send, which is where it has always
/// surfaced, so saving an account does not start failing on servers that reject
/// probes.
pub async fn check_certificate(creds: &Creds) -> Result<()> {
    let host = if creds.smtp_host.is_empty() {
        creds.host.as_str()
    } else {
        creds.smtp_host.as_str()
    };
    let port = if creds.smtp_port == 0 {
        587
    } else {
        creds.smtp_port
    };
    let implicit_tls = creds.smtp_tls && !creds.smtp_starttls;
    if !implicit_tls && !creds.smtp_starttls {
        // Plaintext submission: no certificate to check.
        return Ok(());
    }
    let proxy = creds.proxy.resolve();
    let pin = creds.smtp_cert_pin.as_deref();
    let outcome = async {
        let tcp = crate::imap::open_socket(host, port, proxy.as_ref()).await?;
        let tcp = if creds.smtp_starttls {
            starttls_socket(tcp).await?
        } else {
            tcp
        };
        crate::imap::upgrade_to_tls(host, tcp, pin)
            .await
            .map(|_| ())
    }
    .await;
    match outcome {
        Ok(()) => Ok(()),
        Err(err) if is_cert_failure(&err) => Err(as_smtp_cert_error(err)),
        Err(err) => {
            crate::mlog!(
                crate::log::Level::Warn,
                "net",
                "smtp certificate check for {host}:{port} could not complete: {err:#}"
            );
            Ok(())
        }
    }
}

/// Connect, upgrade and log in to the submission server, then quit without
/// sending: whether a server and login the user typed work, before they are
/// saved.
///
/// Stricter than a send about the login: a server that refuses AUTH as a
/// command fails the check rather than being used unauthenticated, or any
/// password typed for it would pass and be saved.
pub async fn check_login(creds: &Creds) -> Result<()> {
    let transport = open_submission_with(creds, true).await?;
    close_submission(transport).await;
    Ok(())
}

fn is_cert_failure(err: &anyhow::Error) -> bool {
    err.downcast_ref::<crate::tls::UntrustedCertificate>()
        .is_some()
}

/// Re-tag a certificate rejection with the submission server's marker. Both
/// servers hand back the same typed error, and the UI has to know which one to
/// probe and which pin to write.
fn as_smtp_cert_error(err: anyhow::Error) -> anyhow::Error {
    match err.downcast_ref::<crate::tls::UntrustedCertificate>() {
        Some(untrusted) => {
            let detail = format!(
                "{}: {}",
                crate::tls::UNTRUSTED_SMTP_CERT_MARKER,
                untrusted.detail()
            );
            err.context(detail)
        }
        None => err,
    }
}

/// Speak SMTP far enough to reach the STARTTLS upgrade and return the raw
/// socket. Used only by the certificate probe (see [`crate::tls::probe`]); no
/// credentials are ever sent over it.
pub(crate) async fn starttls_socket(tcp: tokio::net::TcpStream) -> Result<tokio::net::TcpStream> {
    let transport = with_timeout(
        SMTP_COMMAND_TIMEOUT,
        "smtp greeting",
        SmtpTransport::new(
            SmtpClient::new(),
            BufReader::new(crate::imap::Stream::plain(tcp)),
        ),
    )
    .await?
    .context("smtp connect")?;
    let inner = with_timeout(SMTP_COMMAND_TIMEOUT, "smtp starttls", transport.starttls())
        .await?
        .context("SMTP STARTTLS")?;
    match inner.into_inner() {
        crate::imap::Stream::Plain(tcp, _) => Ok(tcp),
        crate::imap::Stream::Tls(_, _) => Err(anyhow::anyhow!(
            "STARTTLS requested on an already-TLS stream"
        )),
    }
}

#[derive(serde::Deserialize, serde::Serialize, Debug, Default)]
pub struct AttachmentInput {
    pub filename: String,
    pub mime: String,
    /// The file's content, base64 encoded. Unused when `path` is given.
    #[serde(default)]
    pub data: String,
    /// A file to read the content from, so a large file need not travel as
    /// base64. The desktop host only passes files it put in place itself.
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub inline_id: String,
}

impl AttachmentInput {
    /// Keep a scheduled attachment independent of the composer and media cache.
    pub fn snapshot(mut self) -> Result<Self> {
        let content = self.content()?;
        if !self.path.is_empty() {
            self.data = base64::engine::general_purpose::STANDARD.encode(content);
            self.path.clear();
        }
        Ok(self)
    }

    /// How large its content is, a few bytes over at most.
    pub(crate) fn size(&self) -> Result<u64> {
        if self.path.is_empty() {
            return Ok(self.data.len() as u64 / 4 * 3);
        }
        let file = std::fs::metadata(&self.path)
            .with_context(|| format!("read attachment {:?}", self.filename))?;
        Ok(file.len())
    }

    fn content(&self) -> Result<Vec<u8>> {
        if !self.path.is_empty() {
            return std::fs::read(&self.path)
                .with_context(|| format!("read attachment {:?}", self.filename));
        }
        base64::engine::general_purpose::STANDARD
            .decode(&self.data)
            .with_context(|| format!("decode attachment {:?}", self.filename))
    }
}

/// Split composer recipients, including spreadsheet rows/columns and Outlook lists.
/// Commas inside a double-quoted display name (`"Doe, Jane" <j@x>`) or inside
/// the `<...>` address brackets don't split, so quoted contact names survive.
pub(crate) fn parse_addrs(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut in_brackets = false;
    let mut escaped = false;
    for (index, ch) in raw.char_indices() {
        // Recover at spreadsheet cell boundaries, including malformed cells.
        if matches!(ch, '\t' | '\r' | '\n') {
            let entry = current.trim();
            if !entry.is_empty() {
                out.push(entry.to_string());
            }
            current.clear();
            in_quotes = false;
            in_brackets = false;
            escaped = false;
            continue;
        }
        if in_quotes && escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => {
                escaped = true;
                current.push(ch);
            }
            '"' => {
                in_quotes = !in_quotes;
                current.push(ch);
            }
            '<' if !in_quotes => {
                in_brackets = true;
                current.push(ch);
            }
            '>' if !in_quotes => {
                in_brackets = false;
                current.push(ch);
            }
            ',' | ';' if !in_quotes && !in_brackets => {
                let entry = current.trim();
                if !entry.is_empty() {
                    out.push(entry.to_string());
                }
                current.clear();
            }
            ' ' if !in_quotes && !in_brackets && is_bare_email(current.trim()) => {
                let rest = raw[index + 1..].trim_start();
                let next = rest
                    .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
                    .next()
                    .unwrap_or("");
                if rest.is_empty() || is_bare_email(next) {
                    out.push(current.trim().to_string());
                    current.clear();
                } else {
                    current.push(ch);
                }
            }
            _ => current.push(ch),
        }
    }
    let entry = current.trim();
    if !entry.is_empty() {
        out.push(entry.to_string());
    }
    out
}

fn is_bare_email(value: &str) -> bool {
    let mut parts = value.split('@');
    let local = parts.next().unwrap_or("");
    let domain = parts.next().unwrap_or("");
    !local.is_empty()
        && !domain.is_empty()
        && parts.next().is_none()
        && !value
            .chars()
            .any(|c| c.is_whitespace() || "<>,;\"\\".contains(c))
}

/// Split a `Name <addr>` (or bare `addr`) entry into its display name and
/// address. mail-builder's `From<&str> for Address` treats the entire input as
/// the email field — so passing `"Name <addr>"` produces a header like
/// `<Name <addr>>`, which receiving clients render as a malformed recipient
/// (display name "<Name >" with literal angle brackets). Splitting here keeps
/// the display name in `name` where it belongs.
fn split_name_addr(entry: &str) -> (String, String) {
    let (name, addr) = crate::reply::split_angle_addr(entry);
    // Unwrap a quoted display name (`"Doe, Jane"`) and undo its escapes;
    // mail-builder re-encodes the raw name itself.
    let name = if name.len() >= 2 && name.starts_with('"') && name.ends_with('"') {
        name[1..name.len() - 1]
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
            .trim()
            .to_string()
    } else {
        name.to_string()
    };
    (name, addr.to_string())
}

pub fn build_message(
    sender_name: &str,
    from: &str,
    to: &str,
    cc: &str,
    bcc: &str,
    // Whether to write a `Bcc:` header into the MIME. True for copies we keep
    // (Sent, Drafts) so the sender can see who they blind-copied; false for the
    // copy transmitted to recipients, which must not leak the Bcc list (delivery
    // still reaches them via the SMTP envelope's RCPT TO).
    include_bcc: bool,
    subject: &str,
    body: &str,
    html: &str,
    attachments: &[AttachmentInput],
    in_reply_to: &str,
    references: &str,
    reply_to: &str,
    message_id: &str,
) -> Result<Vec<u8>> {
    use mail_builder::{headers::content_type::ContentType, mime::MimePart};

    let to_list = parse_addrs(to);
    let cc_list = parse_addrs(cc);
    let bcc_list = parse_addrs(bcc);
    let reply_to_list = parse_addrs(reply_to);
    let to_pairs: Vec<(String, String)> = to_list.iter().map(|s| split_name_addr(s)).collect();

    let mut builder = MessageBuilder::new()
        .from((sender_name, from))
        .to(to_pairs)
        .subject(subject);

    // Drafts pass a stable id so each autosave overwrites the same Message-ID,
    // letting the IMAP layer find and prune the prior copy. Sends pass "" and
    // let mail-builder mint a fresh one.
    if !message_id.trim().is_empty() {
        // Accept either bare `id@host` or `<id@host>`: mail-builder adds the
        // angle brackets itself, so a pre-bracketed id would emit `<<...>>`.
        builder = builder.message_id(bare_id(message_id));
    }

    if !reply_to_list.is_empty() {
        let reply_to_pairs: Vec<(String, String)> =
            reply_to_list.iter().map(|s| split_name_addr(s)).collect();
        builder = builder.reply_to(reply_to_pairs);
    }

    if !cc_list.is_empty() {
        let cc_pairs: Vec<(String, String)> = cc_list.iter().map(|s| split_name_addr(s)).collect();
        builder = builder.cc(cc_pairs);
    }

    if include_bcc && !bcc_list.is_empty() {
        let bcc_pairs: Vec<(String, String)> =
            bcc_list.iter().map(|s| split_name_addr(s)).collect();
        builder = builder.bcc(bcc_pairs);
    }

    let in_reply_to_bare = bare_id(in_reply_to);
    if !in_reply_to_bare.is_empty() {
        builder = builder.in_reply_to(in_reply_to_bare.as_str());
    }
    let refs_bare: Vec<String> = references
        .split_whitespace()
        .map(bare_id)
        .filter(|tok| !tok.is_empty())
        .collect();
    if !refs_bare.is_empty() {
        let refs_refs: Vec<&str> = refs_bare.iter().map(String::as_str).collect();
        builder = builder.references(refs_refs.as_slice());
    }

    let mut related = Vec::new();
    let mut mixed = Vec::new();
    for att in attachments {
        // A read or decode failure must fail the whole build: silently dropping
        // the attachment would send the message without its file and report
        // success.
        let bytes = att.content()?;
        let part = MimePart::new(&att.mime, bytes);
        let cid = att.inline_id.trim();
        if cid.is_empty() {
            mixed.push(part.attachment(&att.filename));
        } else {
            let part = part.inline().cid(cid);
            if html.is_empty() {
                mixed.push(part);
            } else {
                related.push(part);
            }
        }
    }

    let plain = MimePart::new("text/plain", body);
    let body = if html.is_empty() {
        plain
    } else {
        let html = MimePart::new("text/html", html);
        let html = if related.is_empty() {
            html
        } else {
            // The HTML root and its CID resources belong to the same alternative.
            related.insert(0, html);
            MimePart::new(
                ContentType::new("multipart/related").attribute("type", "text/html"),
                related,
            )
        };
        MimePart::new("multipart/alternative", vec![plain, html])
    };
    let body = if mixed.is_empty() {
        body
    } else {
        mixed.insert(0, body);
        MimePart::new("multipart/mixed", mixed)
    };

    builder
        .body(body)
        .write_to_vec()
        .context("build MIME message")
}

pub async fn send(
    creds: &Creds,
    from_addr: &str,
    sender_name: &str,
    to: &str,
    cc: &str,
    bcc: &str,
    subject: &str,
    body: &str,
    html: &str,
    attachments: &[AttachmentInput],
    in_reply_to: &str,
    references: &str,
    reply_to: &str,
    message_id: &str,
    // Header fields added on top (the Autocrypt header of an account with
    // end-to-end encryption on).
    extra_headers: &[(&str, String)],
    // The account's key when its unencrypted mail goes out signed
    // (`openpgp::outgoing::plain_signer`): PGP/MIME `multipart/signed`.
    signer: Option<&pgp::composed::SignedSecretKey>,
) -> Result<Vec<u8>> {
    let with_extra = |raw: Vec<u8>| -> Result<Vec<u8>> {
        let raw = match signer {
            Some(key) => crate::openpgp::outgoing::sign_wrap(&raw, key)?,
            None => raw,
        };
        Ok(extra_headers.iter().fold(raw, |raw, (name, value)| {
            crate::openpgp::outgoing::add_header(&raw, name, value)
        }))
    };
    // Caller passes the chosen send-as address (primary or a verified alias),
    // already validated against the account; fall back to the IMAP login.
    let from = if from_addr.trim().is_empty() {
        creds.user.as_str()
    } else {
        from_addr.trim()
    };

    let to_list = parse_addrs(to);
    let cc_list = parse_addrs(cc);
    let bcc_list = parse_addrs(bcc);

    // Message-ID resolution. A caller-supplied id wins: the client generates it
    // up front so the optimistic bubble carries the real Message-ID and a quick
    // follow-up reply can thread against it before the Sent copy syncs back.
    // Otherwise, when there's a Bcc we build the message twice — the transmitted
    // copy omits the `Bcc:` header while the Sent copy keeps it — so both must
    // share an explicit Message-ID for replies to thread; without a Bcc we leave
    // it empty and let the SMTP library mint one.
    let message_id = {
        let provided = message_id.trim();
        if !provided.is_empty() {
            provided.to_string()
        } else if bcc_list.is_empty() {
            String::new()
        } else {
            let domain = from.rsplit('@').next().unwrap_or("localhost");
            format!("{}@{}", uuid::Uuid::new_v4(), domain)
        }
    };

    // A signed message names its Message-ID inside the signed part, so it
    // can't be left to the SMTP library.
    let message_id = if message_id.is_empty() && signer.is_some() {
        let domain = from.rsplit('@').next().unwrap_or("localhost");
        format!("{}@{}", uuid::Uuid::new_v4(), domain)
    } else {
        message_id
    };

    let raw = with_extra(build_message(
        sender_name,
        from,
        to,
        cc,
        bcc,
        false,
        subject,
        body,
        html,
        attachments,
        in_reply_to,
        references,
        reply_to,
        &message_id,
    )?)?;

    submit(creds, from, &to_list, &cc_list, &bcc_list, &raw).await?;

    // Return the copy to file in Sent: identical to the transmitted message
    // unless there's a Bcc, in which case we rebuild with the `Bcc:` header (and
    // the same Message-ID) so the user's Sent folder records who they bcc'd.
    if bcc_list.is_empty() {
        Ok(raw)
    } else {
        build_message(
            sender_name,
            from,
            to,
            cc,
            bcc,
            true,
            subject,
            body,
            html,
            attachments,
            in_reply_to,
            references,
            reply_to,
            &message_id,
        )
        .and_then(with_extra)
    }
}

/// Sends end-to-end encrypted (PGP/MIME, signed). One message goes to the To
/// and Cc recipients, one to each Bcc recipient on its own (so nobody learns
/// of a Bcc from the ciphertext's key IDs), and the returned Sent copy is
/// encrypted to us only and keeps the `Bcc:` header.
pub async fn send_encrypted(
    creds: &Creds,
    from_addr: &str,
    sender_name: &str,
    to: &str,
    cc: &str,
    bcc: &str,
    subject: &str,
    body: &str,
    html: &str,
    attachments: &[AttachmentInput],
    in_reply_to: &str,
    references: &str,
    reply_to: &str,
    message_id: &str,
    keys: &crate::openpgp::outgoing::SendKeys,
) -> Result<EncryptedSend> {
    use crate::openpgp::outgoing::wrap;
    let from = if from_addr.trim().is_empty() {
        creds.user.as_str()
    } else {
        from_addr.trim()
    };
    let to_list = parse_addrs(to);
    let cc_list = parse_addrs(cc);
    // Several copies share one Message-ID so replies thread.
    let message_id = match message_id.trim() {
        "" => format!(
            "{}@{}",
            uuid::Uuid::new_v4(),
            from.rsplit('@').next().unwrap_or("localhost")
        ),
        id => id.to_string(),
    };
    let build = |include_bcc: bool| {
        build_message(
            sender_name,
            from,
            to,
            cc,
            bcc,
            include_bcc,
            subject,
            body,
            html,
            attachments,
            in_reply_to,
            references,
            reply_to,
            &message_id,
        )
    };
    // Everything is encrypted before anything goes out, so a crypto error
    // can't leave the mail half sent.
    let transmitted = build(false)?;
    let mut copies: Vec<(Vec<String>, Vec<String>, Vec<String>, Vec<u8>)> = Vec::new();
    if !to_list.is_empty() || !cc_list.is_empty() {
        let mut audience: Vec<&pgp::composed::SignedPublicKey> = keys.to_cc.iter().collect();
        audience.push(&keys.own);
        let raw = wrap(&transmitted, &audience, &keys.signer, &keys.autocrypt)?;
        copies.push((to_list, cc_list, Vec::new(), raw));
    }
    for (entry, key) in &keys.bcc {
        let raw = wrap(
            &transmitted,
            &[key, &keys.own],
            &keys.signer,
            &keys.autocrypt,
        )?;
        copies.push((Vec::new(), Vec::new(), vec![entry.clone()], raw));
    }
    let sent_copy = wrap(&build(true)?, &[&keys.own], &keys.signer, &keys.autocrypt)?;

    // One session carries every copy. Until one has gone out, a failure fails
    // the send: nothing was delivered, so a retry is clean (and a refused
    // To/Cc copy, which goes first, never turns into a Bcc-only send). After
    // that, a refused copy is reported per recipient rather than failing the
    // send: a retry would deliver the others twice, and the Sent copy would be
    // skipped.
    let addrs = |to: &[String], cc: &[String], bcc: &[String]| -> Vec<String> {
        to.iter()
            .chain(cc)
            .chain(bcc)
            .map(|entry| bare_addr(entry))
            .collect()
    };
    let mut session: Option<Submission> = None;
    let mut undelivered = Vec::new();
    let mut unconfirmed = Vec::new();
    let mut delivered_any = false;
    for (at, (to, cc, bcc, raw)) in copies.iter().enumerate() {
        if session.is_none() {
            match open_submission(creds)
                .await
                .map_err(classify_connection_error)
            {
                Ok(transport) => session = Some(transport),
                Err(err) if !delivered_any => return Err(err),
                Err(err) => {
                    // The server can't be reached or won't let us in: no later
                    // copy would fare better, and each try would log in again.
                    crate::mlog!(
                        crate::log::Level::Warn,
                        "mail.send",
                        "encrypted copies not delivered, no SMTP session: {err:#}"
                    );
                    for (to, cc, bcc, _) in &copies[at..] {
                        undelivered.extend(addrs(to, cc, bcc));
                    }
                    break;
                }
            }
        }
        let transport = session.as_mut().expect("session opened above");
        match deliver(transport, from, to, cc, bcc, raw).await {
            Ok(()) => delivered_any = true,
            Err(err) if !delivered_any => return Err(err),
            Err(err) => {
                // The session is mid-transaction or gone: start a new one for
                // the next copy.
                session = None;
                crate::mlog!(
                    crate::log::Level::Warn,
                    "mail.send",
                    "encrypted copy not delivered: {err:#}"
                );
                // The server may have taken it before the reply was lost:
                // sending it again could deliver it twice.
                if err.is::<UnconfirmedDelivery>() {
                    unconfirmed.extend(addrs(to, cc, bcc));
                } else {
                    undelivered.extend(addrs(to, cc, bcc));
                }
            }
        }
    }
    if let Some(transport) = session {
        close_submission(transport).await;
    }
    Ok(EncryptedSend {
        raw: sent_copy,
        undelivered,
        unconfirmed,
    })
}

/// An encrypted send that reached at least one recipient.
pub struct EncryptedSend {
    /// The Sent copy (encrypted to us, with the `Bcc:` header).
    pub raw: Vec<u8>,
    /// Bare addresses whose copy the server refused or never took.
    pub undelivered: Vec<String>,
    /// Bare addresses whose copy may have arrived: the connection was lost
    /// after it was handed over, before the server confirmed it.
    pub unconfirmed: Vec<String>,
}

/// Hand one built message to the account's SMTP server: connect, upgrade,
/// authenticate, and deliver `raw` to every To/Cc/Bcc entry's bare address.
async fn submit(
    creds: &Creds,
    from: &str,
    to_list: &[String],
    cc_list: &[String],
    bcc_list: &[String],
    raw: &[u8],
) -> Result<()> {
    let mut transport = open_submission(creds)
        .await
        .map_err(classify_connection_error)?;
    deliver(&mut transport, from, to_list, cc_list, bcc_list, raw).await?;
    close_submission(transport).await;
    Ok(())
}

type Submission = SmtpTransport<BufReader<crate::imap::Stream>>;

fn classify_connection_error(err: anyhow::Error) -> anyhow::Error {
    if err.chain().any(|cause| {
        cause.is::<tokio::time::error::Elapsed>()
            || cause
                .downcast_ref::<std::io::Error>()
                .is_some_and(crate::imap::retryable_connection_io)
            || match cause.downcast_ref::<SmtpError>() {
                Some(SmtpError::Io(err)) => crate::imap::retryable_connection_io(err),
                Some(SmtpError::Transient(_)) => true,
                _ => false,
            }
    }) && !is_cert_failure(&err)
    {
        return err.context(RetryableConnection);
    }
    err
}

/// Connect to the account's SMTP server, upgrade and authenticate: a session
/// that can carry several messages.
async fn open_submission(creds: &Creds) -> Result<Submission> {
    open_submission_with(creds, false).await
}

/// [`open_submission`], failing instead of submitting unauthenticated when
/// `require_auth` and the server doesn't do AUTH at all.
async fn open_submission_with(creds: &Creds, require_auth: bool) -> Result<Submission> {
    // Fall back to the IMAP host if SMTP settings were not provided.
    let host = if creds.smtp_host.is_empty() {
        creds.host.as_str()
    } else {
        creds.smtp_host.as_str()
    };
    let port = if creds.smtp_port == 0 {
        587
    } else {
        creds.smtp_port
    };

    // STARTTLS connects in cleartext, then upgrades after EHLO; implicit TLS
    // wraps the socket up front. smtp_starttls takes precedence over smtp_tls.
    let implicit_tls = creds.smtp_tls && !creds.smtp_starttls;
    let stream = connect_stream(
        host,
        port,
        implicit_tls,
        creds.proxy.resolve().as_ref(),
        creds.smtp_cert_pin.as_deref(),
    )
    .await
    .map_err(as_smtp_cert_error)?;
    let mut transport = with_timeout(
        SMTP_COMMAND_TIMEOUT,
        "smtp greeting",
        SmtpTransport::new(SmtpClient::new(), BufReader::new(stream)),
    )
    .await?
    .context("smtp connect")?;

    if creds.smtp_starttls {
        // `starttls()` issues the command and returns the raw stream to upgrade;
        // we then re-run EHLO over TLS via a transport built without expecting a
        // greeting (the server sends none after STARTTLS).
        let inner = with_timeout(SMTP_COMMAND_TIMEOUT, "smtp starttls", transport.starttls())
            .await?
            .context("SMTP STARTTLS")?;
        let tcp = match inner.into_inner() {
            crate::imap::Stream::Plain(tcp, _) => tcp,
            crate::imap::Stream::Tls(_, _) => {
                return Err(anyhow::anyhow!(
                    "STARTTLS requested on an already-TLS stream"
                ));
            }
        };
        let tls = crate::imap::upgrade_to_tls(host, tcp, creds.smtp_cert_pin.as_deref())
            .await
            .map_err(as_smtp_cert_error)?;
        let upgraded = crate::imap::Stream::tls(Box::new(tls));
        transport = with_timeout(
            SMTP_COMMAND_TIMEOUT,
            "smtp ehlo",
            SmtpTransport::new(
                SmtpClient::new().without_greeting(),
                BufReader::new(upgraded),
            ),
        )
        .await?
        .context("smtp connect (post-STARTTLS)")?;
    }

    let secret = if creds.is_oauth() {
        creds.access_token.clone().unwrap_or_default()
    } else {
        creds.password.clone()
    };
    let credentials = Credentials::new(creds.user.clone(), secret.clone());
    let mechanisms = if creds.is_oauth() {
        vec![Mechanism::Xoauth2]
    } else {
        vec![Mechanism::Plain, Mechanism::Login]
    };
    // AUTH explicitly instead of try_login: try_login silently skips auth when
    // the EHLO capabilities include none of our mechanisms, which would surface
    // later as a confusing RCPT/DATA rejection instead of an auth error. Try
    // each mechanism in order; only a command-level rejection (502/503/504 —
    // the server doesn't do AUTH at all) falls through to unauthenticated
    // submission, preserving relays that accept mail without login. An empty
    // secret means a deliberately unauthenticated relay; skip AUTH entirely.
    if !secret.is_empty() {
        let mut authed = false;
        let mut auth_unsupported = true;
        let mut last_err: Option<SmtpError> = None;
        for mechanism in &mechanisms {
            match with_timeout(
                SMTP_COMMAND_TIMEOUT,
                "smtp auth",
                transport.auth(*mechanism, &credentials),
            )
            .await?
            {
                Ok(_) => {
                    authed = true;
                    break;
                }
                Err(err) => {
                    let command_rejected = matches!(
                        &err,
                        SmtpError::Permanent(resp)
                            if resp.has_code(502) || resp.has_code(503) || resp.has_code(504)
                    );
                    if !command_rejected {
                        auth_unsupported = false;
                    }
                    last_err = Some(err);
                }
            }
        }
        if !authed {
            if !auth_unsupported || require_auth {
                let err = last_err.expect("auth failed without an error");
                return Err(anyhow::Error::new(err).context("smtp auth"));
            }
            crate::mlog!(
                crate::log::Level::Warn,
                "mail.send",
                "SMTP server rejected AUTH as unsupported; submitting unauthenticated"
            );
        }
    }

    Ok(transport)
}

/// Deliver one message over an open session.
async fn deliver(
    transport: &mut Submission,
    from: &str,
    to_list: &[String],
    cc_list: &[String],
    bcc_list: &[String],
    raw: &[u8],
) -> Result<()> {
    // SMTP envelope addresses must be bare ("addr@host"); MIME header entries
    // may carry a display name, which the built message already has; here we
    // strip down to the address for RCPT TO.
    let mut recipients = Vec::new();
    for addr in envelope_recipients(to_list, cc_list, bcc_list) {
        recipients.push(EmailAddress::new(addr).context("recipient address")?);
    }
    let envelope = Envelope::new(
        Some(EmailAddress::new(from.to_string()).context("from address")?),
        recipients,
    )
    .context("envelope")?;
    let reply = with_timeout(
        SMTP_DATA_TIMEOUT,
        "smtp send",
        transport.send(SendableEmail::new(envelope, raw.to_vec())),
    )
    .await
    .context(UnconfirmedDelivery)?;
    match reply {
        Ok(_) => Ok(()),
        Err(err @ SmtpError::Transient(_)) => {
            Err(anyhow::Error::new(err).context(RetryableConnection))
        }
        Err(err @ SmtpError::Permanent(_)) => Err(anyhow::Error::new(err).context("smtp send")),
        Err(err) => Err(anyhow::Error::new(err).context(UnconfirmedDelivery)),
    }
}

async fn close_submission(mut transport: Submission) {
    let _ = with_timeout(Duration::from_secs(10), "smtp quit", transport.quit()).await;
}

/// Build the answer to a calendar invitation (RFC 6047 2.4): a readable line
/// and the `METHOD:REPLY` calendar as alternatives of one another, threaded
/// onto the invitation so the organizer's client files it alongside.
pub fn build_invite_reply(
    sender_name: &str,
    from: &str,
    reply: &crate::calendar::ReplyMail,
    in_reply_to: &str,
    references: &str,
) -> Result<Vec<u8>> {
    use mail_builder::headers::content_type::ContentType;
    use mail_builder::mime::MimePart;

    let to_pairs: Vec<(String, String)> = parse_addrs(&reply.to)
        .iter()
        .map(|s| split_name_addr(s))
        .collect();
    let domain = from.rsplit('@').next().unwrap_or("localhost");
    let mut builder = MessageBuilder::new()
        .from((sender_name, from))
        .to(to_pairs)
        .subject(reply.subject.as_str())
        .message_id(format!("{}@{}", uuid::Uuid::new_v4(), domain))
        .body(MimePart::new(
            "multipart/alternative",
            vec![
                MimePart::new("text/plain", reply.body.as_str()),
                MimePart::new(
                    ContentType::new("text/calendar")
                        .attribute("method", "REPLY")
                        .attribute("charset", "utf-8"),
                    reply.ics.as_str(),
                ),
            ],
        ));
    // The builder keeps what it is given by reference until it is written.
    let (in_reply_to, refs) = thread_ids(in_reply_to, references);
    if !in_reply_to.is_empty() {
        builder = builder.in_reply_to(in_reply_to.as_str());
    }
    if !refs.is_empty() {
        let refs: Vec<&str> = refs.iter().map(String::as_str).collect();
        builder = builder.references(refs.as_slice());
    }
    builder.write_to_vec().context("build MIME message")
}

/// The bare `In-Reply-To` id and `References` chain of an answer to the
/// message `in_reply_to`, whose own chain is `references`.
fn thread_ids(in_reply_to: &str, references: &str) -> (String, Vec<String>) {
    let in_reply_to = bare_id(in_reply_to);
    let refs = references
        .split_whitespace()
        .chain(std::iter::once(in_reply_to.as_str()))
        .map(bare_id)
        .filter(|tok| !tok.is_empty())
        .collect();
    (in_reply_to, refs)
}

/// An emoji reaction to send (see [`crate::reaction`]).
pub struct ReactionMail {
    pub to: String,
    pub cc: String,
    pub subject: String,
    /// What clients that don't know reactions show.
    pub body: String,
    pub html: String,
    /// The reaction part.
    pub json: String,
    /// The message it answers, and that message's own chain.
    pub in_reply_to: String,
    pub references: String,
}

/// Build a reaction: ordinary text with the reaction between its plain and
/// HTML forms, where Gmail asks for it, since some clients show an
/// alternative's first part and some its last.
pub fn build_reaction(sender_name: &str, from: &str, mail: &ReactionMail) -> Result<Vec<u8>> {
    use mail_builder::headers::content_type::ContentType;
    use mail_builder::mime::MimePart;

    let pairs = |list: &str| -> Vec<(String, String)> {
        parse_addrs(list)
            .iter()
            .map(|entry| split_name_addr(entry))
            .collect()
    };
    let domain = from.rsplit('@').next().unwrap_or("localhost");
    let mut builder = MessageBuilder::new()
        .from((sender_name, from))
        .to(pairs(&mail.to))
        .subject(mail.subject.as_str())
        .message_id(format!("{}@{}", uuid::Uuid::new_v4(), domain))
        .body(MimePart::new(
            "multipart/alternative",
            vec![
                MimePart::new("text/plain", mail.body.as_str()),
                MimePart::new(
                    ContentType::new(crate::reaction::REACTION_MIME).attribute("charset", "utf-8"),
                    mail.json.as_str(),
                ),
                MimePart::new("text/html", mail.html.as_str()),
            ],
        ));
    let cc = pairs(&mail.cc);
    if !cc.is_empty() {
        builder = builder.cc(cc);
    }
    let (in_reply_to, refs) = thread_ids(&mail.in_reply_to, &mail.references);
    let refs: Vec<&str> = refs.iter().map(String::as_str).collect();
    builder
        .in_reply_to(in_reply_to.as_str())
        .references(refs.as_slice())
        .write_to_vec()
        .context("build MIME message")
}

/// Send [`build_reaction`]'s message. Returns it for the Sent copy.
pub async fn send_reaction(
    creds: &Creds,
    from: &str,
    sender_name: &str,
    mail: &ReactionMail,
) -> Result<Vec<u8>> {
    let raw = build_reaction(sender_name, from, mail)?;
    let (to, cc) = (parse_addrs(&mail.to), parse_addrs(&mail.cc));
    submit(creds, from, &to, &cc, &[], &raw).await?;
    Ok(raw)
}

/// Send [`build_invite_reply`]'s message. Returns it for the Sent copy.
pub async fn send_invite_reply(
    creds: &Creds,
    from_addr: &str,
    sender_name: &str,
    reply: &crate::calendar::ReplyMail,
    in_reply_to: &str,
    references: &str,
) -> Result<Vec<u8>> {
    let from = if from_addr.trim().is_empty() {
        creds.user.as_str()
    } else {
        from_addr.trim()
    };
    let raw = build_invite_reply(sender_name, from, reply, in_reply_to, references)?;
    submit(creds, from, &parse_addrs(&reply.to), &[], &[], &raw).await?;
    Ok(raw)
}

/// Flatten to/cc/bcc header entries into the bare envelope address list,
/// dropping case-insensitive duplicates so no recipient gets two RCPT TOs.
fn envelope_recipients(to: &[String], cc: &[String], bcc: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for entry in to.iter().chain(cc.iter()).chain(bcc.iter()) {
        let bare = bare_addr(entry);
        if seen.insert(bare.to_lowercase()) {
            out.push(bare);
        }
    }
    out
}

/// Extract the bare email address from a "Name <addr>" header entry, or return
/// the input when it's already a bare address. SMTP `RCPT TO` rejects the
/// display-name form, so all envelope addresses pass through this first.
pub(crate) fn bare_addr(entry: &str) -> String {
    crate::reply::split_angle_addr(entry).1.to_string()
}

/// Strip angle brackets and surrounding whitespace from a Message-ID token,
/// leaving a bare `id@host`. The MessageBuilder rewraps with `<...>`.
fn bare_id(token: &str) -> String {
    token
        .trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .trim()
        .to_string()
}

/// The bare addresses in `raw`, as a composer field takes them, deduplicated and
/// joined with `, `. An entry that isn't an address is an error.
pub fn normalize_recipients(raw: &str) -> Result<String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for entry in parse_addrs(raw) {
        let addr = bare_addr(&entry);
        anyhow::ensure!(is_bare_email(&addr), "{entry} is not an email address");
        if seen.insert(addr.to_lowercase()) {
            out.push(addr);
        }
    }
    Ok(out.join(", "))
}

/// What a forward made by a rule says it is (RFC 3834), so that no rule
/// forwards it again: two rules forwarding to each other would never stop.
const RULE_FORWARD_MARK: &str = "auto-forwarded";

/// Whether `raw` is a forward a rule made, here or elsewhere.
pub fn is_rule_forward(raw: &[u8]) -> bool {
    mailparse::parse_headers(raw).is_ok_and(|(headers, _)| {
        use mailparse::MailHeaderMap as _;
        headers
            .get_first_value("Auto-Submitted")
            .is_some_and(|value| value.trim().to_lowercase().starts_with(RULE_FORWARD_MARK))
    })
}

/// A forward of `original` for a rule: what it says inline, as the composer's
/// plain forward does, and the original itself attached whole, so nothing of it
/// (its HTML, files, signature) is lost to the reading.
pub fn build_rule_forward(
    sender_name: &str,
    from: &str,
    to: &str,
    original: &[u8],
) -> Result<Vec<u8>> {
    use mail_builder::{headers::raw::Raw, mime::MimePart};

    // Read without our keys: an encrypted original goes out as it came, and
    // its text must not ride along in the clear.
    let message = crate::parse::parse_message_with(
        original,
        None,
        &crate::openpgp::keyring::Keyring::default(),
    );
    let encrypted = message
        .crypto
        .as_ref()
        .is_some_and(|crypto| crypto.encrypted);
    let date = mailparse::parse_headers(original)
        .ok()
        .and_then(|(headers, _)| {
            use mailparse::MailHeaderMap as _;
            headers.get_first_value("Date")
        })
        .unwrap_or_default();
    let from_line = if message.from_name.is_empty() {
        message.from_addr.clone()
    } else {
        format!("{} <{}>", message.from_name, message.from_addr)
    };
    let subject = message.subject.trim();
    let header: Vec<String> = [
        ("From", from_line.as_str()),
        ("Date", date.trim()),
        (
            "Subject",
            if subject.is_empty() {
                "(no subject)"
            } else {
                subject
            },
        ),
        ("To", message.to.trim()),
        ("Cc", message.cc.trim()),
    ]
    .into_iter()
    .filter(|(_, value)| !value.is_empty())
    .map(|(label, value)| format!("{label}: {value}"))
    .collect();
    let text = match &message.body_html {
        _ if encrypted => String::new(),
        Some(html) => crate::parse::html_to_text(html),
        None => message.body.clone(),
    };
    let body = format!(
        "---------- Forwarded message ---------\n{}\n\n{}",
        header.join("\n"),
        text.trim_end()
    );

    let forwarded_subject = if subject.is_empty() {
        "Fwd: (no subject)".to_string()
    } else if crate::quote::is_forward_subject(subject) {
        subject.to_string()
    } else {
        format!("Fwd: {subject}")
    };
    let filename = format!(
        "{}.eml",
        if subject.is_empty() {
            "message"
        } else {
            subject
        }
    );
    // An attached message is never base64 (RFC 2046 5.2.1): its own parts say
    // how they are encoded.
    let encoding = if original.is_ascii() { "7bit" } else { "8bit" };
    let attached = MimePart::new("message/rfc822", original.to_vec())
        .attachment(filename)
        .transfer_encoding(encoding);
    use mail_builder::headers::address::Address;
    let name = sender_name.trim();
    let sender = Address::new_address((!name.is_empty()).then_some(name), from);
    let recipients: Vec<Address> = parse_addrs(to)
        .into_iter()
        .map(|entry| Address::new_address(None::<&str>, bare_addr(&entry)))
        .collect();
    let domain = from.rsplit('@').next().unwrap_or("localhost");
    MessageBuilder::new()
        .from(sender)
        .to(recipients)
        .message_id(format!("{}@{domain}", uuid::Uuid::new_v4()))
        .subject(forwarded_subject)
        .header("Auto-Submitted", Raw::new(RULE_FORWARD_MARK))
        .body(MimePart::new(
            "multipart/mixed",
            vec![MimePart::new("text/plain", body), attached],
        ))
        .write_to_vec()
        .context("build MIME message")
}

/// Send a rule's forward of `original` to `to` from `from`. Answers with what
/// went out, for the Sent folder.
pub async fn send_rule_forward(
    creds: &Creds,
    from: &str,
    sender_name: &str,
    to: &str,
    original: &[u8],
) -> Result<Vec<u8>> {
    let raw = build_rule_forward(sender_name, from, to, original)?;
    submit(creds, from, &parse_addrs(to), &[], &[], &raw).await?;
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::{
        as_smtp_cert_error, bare_addr, bare_id, build_message, build_rule_forward, is_rule_forward,
        normalize_recipients, parse_addrs, split_name_addr,
    };

    #[test]
    fn recipients_normalize_to_bare_addresses() {
        assert_eq!(
            normalize_recipients("Ann <ann@example.com>; bob@example.org, ANN@example.com")
                .unwrap(),
            "ann@example.com, bob@example.org"
        );
        assert_eq!(normalize_recipients("  ").unwrap(), "");
        assert!(normalize_recipients("not an address").is_err());
    }

    #[test]
    fn a_rule_forward_of_encrypted_mail_says_nothing_of_its_text() {
        use crate::openpgp::{keyring, keys, outgoing};
        let secret = keys::generate(&["fwd-test@example.com".to_string()]).unwrap();
        let public = secret.to_public_key();
        let plain = "From: carol@example.net\r\n\
            To: fwd-test@example.com\r\n\
            Subject: Secret plans\r\n\
            Content-Type: text/plain; charset=utf-8\r\n\
            \r\n\
            The vault code is 4711.\r\n";
        let encrypted = outgoing::wrap(plain.as_bytes(), &[&public], &secret, "").unwrap();
        // Keys that could read it are in effect, as they are in the app.
        keyring::replace(keyring::Keyring {
            own: vec![keyring::own_key("fwd-test", secret, true)],
            ..Default::default()
        });
        let raw =
            build_rule_forward("", "fwd-test@example.com", "dan@example.org", &encrypted).unwrap();
        let text = String::from_utf8_lossy(&raw);
        // Words, as random boundaries and ciphertext can hold any digits.
        assert!(!text.contains("vault code"), "{text}");
        assert!(text.contains("-----BEGIN PGP MESSAGE-----"), "{text}");
    }

    #[test]
    fn a_rule_forward_carries_the_original_and_says_what_it_is() {
        let original = "From: Carol Example <carol@example.net>\r\n\
            To: me@example.com\r\n\
            Date: Mon, 2 Nov 2026 09:00:00 +0000\r\n\
            Subject: Lunch \u{e9}\r\n\
            Message-ID: <lunch@example.net>\r\n\
            Content-Type: text/plain; charset=utf-8\r\n\
            Content-Transfer-Encoding: 8bit\r\n\
            \r\n\
            Noon at the caf\u{e9}?\r\n";
        let raw = build_rule_forward(
            "Me",
            "me@example.com",
            "dan@example.org",
            original.as_bytes(),
        )
        .unwrap();
        assert!(is_rule_forward(&raw));
        assert!(!is_rule_forward(original.as_bytes()));
        let text = String::from_utf8(raw.clone()).unwrap();
        assert!(text.contains("Content-Type: message/rfc822"), "{text}");
        assert!(text.contains("Content-Transfer-Encoding: 8bit"), "{text}");
        // The original goes in whole, as it was.
        assert!(text.contains(original), "{text}");

        assert!(text.contains("From: \"Me\" <me@example.com>\r\n"), "{text}");
        assert!(text.contains("To: <dan@example.org>\r\n"), "{text}");
        assert!(text.contains("@example.com>\r\n"), "{text}");
        let parsed = crate::parse::parse_message(&raw, None);
        assert_eq!(parsed.subject, "Fwd: Lunch \u{e9}");
        assert_eq!(parsed.from_addr, "me@example.com");
        assert_eq!(parsed.to, "dan@example.org");
        assert!(
            parsed
                .body
                .contains("---------- Forwarded message ---------")
        );
        assert!(
            parsed
                .body
                .contains("From: Carol Example <carol@example.net>")
        );
        assert!(parsed.body.contains("Noon at the caf\u{e9}?"));
    }

    /// A send and a sync fail the same way inside rustls; only the marker tells
    /// the UI which server to show and which pin to write. Without the re-tag a
    /// refused submission server would pin the IMAP server instead.
    #[test]
    fn certificate_failures_from_submission_carry_the_smtp_marker() {
        let refused = crate::tls::UntrustedCertificate::from_io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            rustls::Error::InvalidCertificate(rustls::CertificateError::Other(rustls::OtherError(
                std::sync::Arc::new(std::io::Error::other("CaUsedAsEndEntity")),
            ))),
        ));
        let tagged = as_smtp_cert_error(refused);
        assert!(super::is_cert_failure(&tagged));
        let tagged = tagged.to_string();
        assert!(
            tagged.starts_with(crate::tls::UNTRUSTED_SMTP_CERT_MARKER),
            "{tagged}"
        );
        assert!(tagged.contains("CaUsedAsEndEntity"), "{tagged}");

        // Anything else is passed through untouched.
        let offline = anyhow::anyhow!("tcp connect: connection refused");
        assert_eq!(
            as_smtp_cert_error(offline).to_string(),
            "tcp connect: connection refused"
        );
    }

    #[test]
    fn retries_transport_interruptions_but_not_tls_protocol_errors() {
        use std::io::{Error, ErrorKind};
        let classify = |kind| super::classify_connection_error(Error::from(kind).into());
        assert!(classify(ErrorKind::ConnectionReset).is::<super::RetryableConnection>());
        assert!(!classify(ErrorKind::InvalidData).is::<super::RetryableConnection>());
    }

    #[test]
    fn parse_addrs_splits_and_trims() {
        assert_eq!(
            parse_addrs("a@x.com, Bob <b@y.com> ,, c@z.com"),
            vec!["a@x.com", "Bob <b@y.com>", "c@z.com"]
        );
        assert!(parse_addrs("").is_empty());
    }

    #[test]
    fn parse_addrs_accepts_spreadsheet_and_outlook_lists() {
        for malformed in ["Bob <b@y.com", "\"Bob <b@y.com"] {
            assert_eq!(
                parse_addrs(&format!("{malformed}\tc@z.com\r\nd@w.com\r\n")),
                [malformed, "c@z.com", "d@w.com"]
            );
        }
        for separator in [",", "; ", "\t", "\r\n", " ", "  "] {
            assert_eq!(
                parse_addrs(&format!("a@x.com{separator}b@y.com")),
                ["a@x.com", "b@y.com"]
            );
        }
        assert_eq!(
            parse_addrs("a@x.com\tb@y.com\r\nc@z.com\td@z.com\r\n"),
            ["a@x.com", "b@y.com", "c@z.com", "d@z.com"]
        );
        assert_eq!(
            parse_addrs("Alice Smith <a@x.com>; \"Doe, Jane\" <b@y.com>"),
            ["Alice Smith <a@x.com>", "\"Doe, Jane\" <b@y.com>"]
        );
        assert_eq!(
            parse_addrs("Email\na@x.com\tinvalid"),
            ["Email", "a@x.com", "invalid"]
        );
        assert_eq!(
            parse_addrs(r#""A \" B" <a@x.com>; b@y.com"#),
            [r#""A \" B" <a@x.com>"#, "b@y.com"]
        );
    }

    #[test]
    fn parse_addrs_keeps_quoted_and_bracketed_commas() {
        assert_eq!(
            parse_addrs("\"Doe, Jane\" <j@x.com>, a@y.com"),
            vec!["\"Doe, Jane\" <j@x.com>", "a@y.com"]
        );
        // Unterminated quote: the rest of the string stays one entry rather
        // than producing bogus half-recipients.
        assert_eq!(
            parse_addrs("\"Doe, Jane <j@x.com>"),
            vec!["\"Doe, Jane <j@x.com>"]
        );
    }

    #[test]
    fn envelope_recipients_dedupes_case_insensitively() {
        let to = vec!["Alice <a@x.com>".to_string(), "b@y.com".to_string()];
        let cc = vec!["A@X.COM".to_string()];
        let bcc = vec!["b@y.com".to_string(), "c@z.com".to_string()];
        assert_eq!(
            super::envelope_recipients(&to, &cc, &bcc),
            vec!["a@x.com", "b@y.com", "c@z.com"]
        );
    }

    #[test]
    fn build_message_rejects_undecodable_attachment() {
        let atts = vec![super::AttachmentInput {
            filename: "broken.bin".into(),
            mime: "application/octet-stream".into(),
            data: "not!!valid@@base64".into(),
            path: String::new(),
            inline_id: String::new(),
        }];
        let err = build_message(
            "Alice",
            "alice@x.com",
            "bob@y.com",
            "",
            "",
            false,
            "Subject",
            "body",
            "",
            &atts,
            "",
            "",
            "",
            "",
        )
        .expect_err("must fail instead of sending without the attachment");
        assert!(err.to_string().contains("broken.bin"), "{err:#}");
    }

    #[test]
    fn build_message_reads_attachment_from_path() {
        let dir = std::env::temp_dir().join(format!("meron-att-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("notes.txt");
        std::fs::write(&path, b"from disk").unwrap();
        let build = |path: &std::path::Path| {
            let atts = vec![super::AttachmentInput {
                filename: "notes.txt".into(),
                mime: "text/plain".into(),
                path: path.to_string_lossy().into_owned(),
                ..Default::default()
            }];
            build_message(
                "Alice",
                "alice@x.com",
                "bob@y.com",
                "",
                "",
                false,
                "Subject",
                "body",
                "",
                &atts,
                "",
                "",
                "",
                "",
            )
        };
        let raw = build(&path).unwrap();
        let parsed = mailparse::parse_mail(&raw).unwrap();
        let part = parsed.subparts.iter().find(|part| {
            part.ctype.mimetype == "text/plain" && part.get_body_raw().unwrap() == b"from disk"
        });
        assert!(part.is_some(), "attachment read from the file");

        let err = build(&dir.join("missing.txt")).expect_err("a missing file must fail the build");
        assert!(err.to_string().contains("notes.txt"), "{err:#}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn build_message_addresses_quoted_comma_recipient() {
        let raw = build_message(
            "Alice",
            "alice@x.com",
            "\"Doe, Jane\" <j@x.com>",
            "",
            "",
            false,
            "Subject",
            "body",
            "",
            &[],
            "",
            "",
            "",
            "",
        )
        .expect("build_message");
        let raw = String::from_utf8(raw).expect("utf8");
        assert!(raw.contains("<j@x.com>"), "{raw}");
        // The display name must stay attached to the one recipient, not split
        // into a second bogus address.
        assert!(!raw.contains("<Doe>"), "{raw}");
    }

    #[test]
    fn split_name_addr_handles_named_quoted_and_bare() {
        assert_eq!(
            split_name_addr("Alice Example <a@x.com>"),
            ("Alice Example".to_string(), "a@x.com".to_string())
        );
        assert_eq!(
            split_name_addr("\"Quoted Name\" <a@x.com>"),
            ("Quoted Name".to_string(), "a@x.com".to_string())
        );
        assert_eq!(
            split_name_addr(" a@x.com "),
            (String::new(), "a@x.com".to_string())
        );
        assert_eq!(
            split_name_addr("\"Doe, Jane\" <j@x.com>"),
            ("Doe, Jane".to_string(), "j@x.com".to_string())
        );
        assert_eq!(
            split_name_addr("\"Ada \\\"Lovelace\\\"\" <a@x.com>"),
            ("Ada \"Lovelace\"".to_string(), "a@x.com".to_string())
        );
    }

    #[test]
    fn an_address_inside_a_quoted_name_is_never_the_recipient() {
        for (entry, name) in [
            (
                r#""Ada <eve@example.com>" <ada@example.com>"#,
                "Ada <eve@example.com>",
            ),
            (
                r#""Ada \" <eve@example.com>" <ada@example.com>"#,
                "Ada \" <eve@example.com>",
            ),
        ] {
            assert_eq!(bare_addr(entry), "ada@example.com");
            assert_eq!(crate::reply::bare_addr(entry), "ada@example.com");
            assert_eq!(
                split_name_addr(entry),
                (name.to_string(), "ada@example.com".to_string())
            );
        }
    }

    #[test]
    fn bare_addr_strips_display_name() {
        assert_eq!(bare_addr("Alice <a@x.com>"), "a@x.com");
        assert_eq!(bare_addr("a@x.com"), "a@x.com");
    }

    #[test]
    fn bare_id_strips_angle_brackets() {
        assert_eq!(bare_id("<id@host>"), "id@host");
        assert_eq!(bare_id(" id@host "), "id@host");
    }

    fn build(message_id: &str, bcc: &str, include_bcc: bool) -> String {
        let raw = build_message(
            "Alice",
            "alice@x.com",
            "bob@y.com",
            "",
            bcc,
            include_bcc,
            "Subject",
            "body",
            "",
            &[],
            "parent@x.com",
            "root@x.com parent@x.com",
            "",
            message_id,
        )
        .expect("build_message");
        String::from_utf8(raw).expect("utf8")
    }

    #[test]
    fn build_message_emits_single_bracketed_message_id() {
        // Bare and pre-bracketed ids must both come out as a single <id@host>.
        for input in ["itest@x.com", "<itest@x.com>"] {
            let raw = build(input, "", false);
            assert!(raw.contains("Message-ID: <itest@x.com>"), "raw: {raw}");
            assert!(!raw.contains("<<"), "double-bracketed Message-ID in: {raw}");
        }
    }

    #[test]
    fn build_message_threads_via_reply_headers() {
        let raw = build("", "", false);
        assert!(raw.contains("In-Reply-To: <parent@x.com>"), "raw: {raw}");
        assert!(
            raw.contains("References: <root@x.com> <parent@x.com>"),
            "raw: {raw}"
        );
    }

    #[test]
    fn build_message_keeps_bcc_only_for_kept_copies() {
        let kept = build("", "secret@z.com", true);
        assert!(
            kept.contains("secret@z.com"),
            "kept copy must carry Bcc: {kept}"
        );
        let wire = build("", "secret@z.com", false);
        assert!(
            !wire.contains("secret@z.com"),
            "wire copy must not leak Bcc: {wire}"
        );
    }

    #[test]
    fn inline_image_send_parses_back_with_media_refs() {
        // Full send-side/receive-side roundtrip for composer inline images:
        // the built MIME's `cid:` refs must come back from parse_message with
        // every `cid:` rewritten to the served `/media/<key>` path, so a
        // message sent from Meron renders its inline images in Meron too.
        use base64::Engine as _;
        use mailparse::MailHeaderMap as _;
        let mut atts = vec![
            super::AttachmentInput {
                filename: "pasted-image-1.png".into(),
                mime: "image/png".into(),
                data: base64::engine::general_purpose::STANDARD.encode([1u8, 2, 3]),
                path: String::new(),
                inline_id: "meron-image-1784002518563-a1b2c3d@meron".into(),
            },
            super::AttachmentInput {
                filename: "pasted-image-2.png".into(),
                mime: "image/png".into(),
                data: base64::engine::general_purpose::STANDARD.encode([9u8, 8, 7]),
                path: String::new(),
                inline_id: "meron-image-1784002609378-x9y8z7w@meron".into(),
            },
        ];
        let html = r#"<p>one</p><img src="cid:meron-image-1784002518563-a1b2c3d@meron" alt="pasted-image-1.png"><p>two</p><img src="cid:meron-image-1784002609378-x9y8z7w@meron" alt="pasted-image-2.png"><p>bye</p>"#;
        let raw = build_message(
            "Alice",
            "alice@x.com",
            "bob@y.com",
            "",
            "",
            false,
            "Subject",
            "plain fallback",
            html,
            &atts,
            "",
            "",
            "",
            "",
        )
        .expect("build_message");

        let mime = mailparse::parse_mail(&raw).unwrap();
        assert_eq!(mime.ctype.mimetype, "multipart/alternative");
        assert_eq!(mime.subparts.len(), 2);
        assert_eq!(mime.subparts[0].ctype.mimetype, "text/plain");
        let related = &mime.subparts[1];
        assert_eq!(related.ctype.mimetype, "multipart/related");
        assert_eq!(related.ctype.params["type"], "text/html");
        assert_eq!(related.subparts.len(), 3);
        assert_eq!(related.subparts[0].ctype.mimetype, "text/html");
        assert_eq!(related.subparts[0].get_body().unwrap().trim_end(), html);
        for (part, att) in related.subparts[1..].iter().zip(&atts) {
            assert_eq!(part.ctype.mimetype, "image/png");
            assert_eq!(
                part.headers.get_first_value("Content-Disposition").unwrap(),
                "inline"
            );
            assert_eq!(
                part.headers.get_first_value("Content-ID").unwrap(),
                format!("<{}>", att.inline_id)
            );
        }

        atts.push(super::AttachmentInput {
            filename: "notes.txt".into(),
            mime: "text/plain".into(),
            data: "bm90ZXM=".into(),
            path: String::new(),
            inline_id: String::new(),
        });
        let mixed_raw = build_message(
            "Alice",
            "alice@example.com",
            "bob@example.com",
            "",
            "",
            false,
            "Subject",
            "plain fallback",
            html,
            &atts,
            "",
            "",
            "",
            "",
        )
        .unwrap();
        let mixed = mailparse::parse_mail(&mixed_raw).unwrap();
        assert_eq!(mixed.ctype.mimetype, "multipart/mixed");
        assert_eq!(mixed.subparts.len(), 2);
        assert_eq!(mixed.subparts[0].ctype.mimetype, "multipart/alternative");
        assert_eq!(
            mixed.subparts[0].subparts[1].ctype.mimetype,
            "multipart/related"
        );
        let disposition = mixed.subparts[1].get_content_disposition();
        assert_eq!(
            disposition.disposition,
            mailparse::DispositionType::Attachment
        );
        assert_eq!(disposition.params["filename"], "notes.txt");

        let root =
            std::env::temp_dir().join(format!("meron-inline-roundtrip-{}", std::process::id()));
        let ctx = crate::parse::MediaCtx {
            root: root.clone(),
            account: "acct".into(),
            folder: "Sent".into(),
            uid: 1,
        };
        let msg = crate::parse::parse_message(&raw, Some(&ctx));
        let _ = std::fs::remove_dir_all(&root);

        let html_out = msg.body_html.expect("html kept");
        assert!(
            !html_out.contains("cid:"),
            "unrewritten cid ref: {html_out}"
        );
        assert!(html_out.contains("/media/acct/Sent/1/0.png"), "{html_out}");
        assert!(html_out.contains("/media/acct/Sent/1/1.png"), "{html_out}");
        assert_eq!(msg.attachments.len(), 2);
    }
}

#[cfg(test)]
pub(crate) mod encrypted_send_tests {
    use super::send_encrypted;
    use crate::openpgp::keys;
    use crate::openpgp::outgoing::SendKeys;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    /// What the fake submission server saw: connections opened and, per
    /// accepted message, the RCPT TO addresses it went to.
    #[derive(Default)]
    pub(crate) struct Seen {
        connections: usize,
        pub(crate) delivered: Vec<Vec<String>>,
    }

    /// A plaintext SMTP server without AUTH that refuses RCPT for `refuse`.
    pub(crate) async fn fake_smtp(refuse: &'static str) -> (u16, Arc<Mutex<Seen>>) {
        fake_smtp_with_data_reply(refuse, Some(b"250 queued\r\n")).await
    }

    async fn fake_smtp_with_data_reply(
        refuse: &'static str,
        data_reply: Option<&'static [u8]>,
    ) -> (u16, Arc<Mutex<Seen>>) {
        fake_smtp_dropping(refuse, data_reply, "").await
    }

    /// Like `fake_smtp_with_data_reply`, but takes a message for `drop_for`
    /// and then hangs up without confirming it.
    async fn fake_smtp_dropping(
        refuse: &'static str,
        data_reply: Option<&'static [u8]>,
        drop_for: &'static str,
    ) -> (u16, Arc<Mutex<Seen>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Seen::default()));
        let log = seen.clone();
        tokio::spawn(async move {
            loop {
                let Ok((socket, _)) = listener.accept().await else {
                    return;
                };
                log.lock().unwrap().connections += 1;
                let log = log.clone();
                tokio::spawn(async move {
                    let (read, mut write) = socket.into_split();
                    let mut lines = BufReader::new(read).lines();
                    write.write_all(b"220 fake\r\n").await.unwrap();
                    let mut rcpts = Vec::new();
                    // MAIL inside an open transaction is refused (RFC 5321 4.1.4).
                    let mut in_mail = false;
                    while let Ok(Some(line)) = lines.next_line().await {
                        let upper = line.to_ascii_uppercase();
                        let reply: &[u8] =
                            if upper.starts_with("EHLO") {
                                b"250-fake\r\n250 8BITMIME\r\n"
                            } else if upper.starts_with("MAIL") && in_mail {
                                b"503 nested MAIL command\r\n"
                            } else if upper.starts_with("MAIL") {
                                in_mail = true;
                                rcpts.clear();
                                b"250 ok\r\n"
                            } else if upper.starts_with("RCPT") {
                                let addr = line
                                    .split(['<', '>'])
                                    .nth(1)
                                    .unwrap_or_default()
                                    .to_string();
                                if addr == refuse {
                                    b"550 no such user\r\n"
                                } else {
                                    rcpts.push(addr);
                                    b"250 ok\r\n"
                                }
                            } else if upper == "DATA" {
                                write.write_all(b"354 go\r\n").await.unwrap();
                                while let Ok(Some(body)) = lines.next_line().await {
                                    if body == "." {
                                        break;
                                    }
                                }
                                in_mail = false;
                                log.lock()
                                    .unwrap()
                                    .delivered
                                    .push(std::mem::take(&mut rcpts));
                                let dropped =
                                    log.lock().unwrap().delivered.last().is_some_and(|rcpts| {
                                        rcpts.iter().any(|addr| addr == drop_for)
                                    });
                                if dropped {
                                    return;
                                }
                                let Some(reply) = data_reply else { return };
                                reply
                            } else if upper == "RSET" {
                                in_mail = false;
                                b"250 ok\r\n"
                            } else if upper == "QUIT" {
                                let _ = write.write_all(b"221 bye\r\n").await;
                                return;
                            } else {
                                b"250 ok\r\n"
                            };
                        if write.write_all(reply).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });
        (port, seen)
    }

    fn creds(port: u16) -> crate::imap::Creds {
        crate::imap::Creds {
            host: "127.0.0.1".to_string(),
            port: 993,
            user: "me@example.org".to_string(),
            password: String::new(),
            tls: false,
            starttls: false,
            smtp_host: "127.0.0.1".to_string(),
            smtp_port: port,
            smtp_tls: false,
            smtp_starttls: false,
            auth_type: "password".to_string(),
            access_token: None,
            refresh_token: None,
            token_expires_at: 0,
            oauth_client_id: String::new(),
            oauth_client_secret: String::new(),
            oauth_token_url: String::new(),
            oauth_scope: String::new(),
            proxy: crate::proxy::ProxyChoice::Direct,
            cert_pin: None,
            smtp_cert_pin: None,
            rejected_grant: None,
        }
    }

    fn send_keys(bcc: &[&str]) -> SendKeys {
        let me = keys::generate(&["me@example.org".into()]).unwrap();
        let peer = |addr: &str| keys::generate(&[addr.to_string()]).unwrap().to_public_key();
        SendKeys {
            own: me.to_public_key(),
            signer: me,
            to_cc: vec![peer("to@example.org")],
            bcc: bcc
                .iter()
                .map(|addr| (addr.to_string(), peer(addr)))
                .collect(),
            autocrypt: "addr=me@example.org; keydata=AA==".to_string(),
        }
    }

    async fn send(port: u16, to: &str, bcc: &[&str]) -> anyhow::Result<super::EncryptedSend> {
        send_encrypted(
            &creds(port),
            "me@example.org",
            "Me",
            to,
            "",
            &bcc.join(", "),
            "Hello",
            "body",
            "",
            &[],
            "",
            "",
            "",
            "",
            &send_keys(bcc),
        )
        .await
    }

    /// A server that refuses AUTH as a command is fine for a send (it may be
    /// an open relay), but a login check against it proves nothing about the
    /// password, so it fails.
    #[tokio::test]
    async fn checking_a_login_fails_where_the_server_does_no_auth() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let Ok((socket, _)) = listener.accept().await else {
                return;
            };
            let (read, mut write) = socket.into_split();
            let mut lines = BufReader::new(read).lines();
            write.write_all(b"220 fake\r\n").await.unwrap();
            while let Ok(Some(line)) = lines.next_line().await {
                let upper = line.to_ascii_uppercase();
                let reply: &[u8] = if upper.starts_with("EHLO") {
                    b"250-fake\r\n250 AUTH PLAIN LOGIN\r\n"
                } else if upper.starts_with("AUTH") {
                    b"502 not implemented\r\n"
                } else {
                    b"221 bye\r\n"
                };
                if write.write_all(reply).await.is_err() {
                    return;
                }
            }
        });
        let mut creds = creds(port);
        creds.password = "anything".into();
        let err = super::check_login(&creds).await.unwrap_err();
        assert!(format!("{err:#}").contains("smtp auth"), "{err:#}");
    }

    #[tokio::test]
    async fn checking_a_login_sends_nothing() {
        let (port, seen) = fake_smtp_with_data_reply("", None).await;
        super::check_login(&creds(port)).await.unwrap();
        assert!(seen.lock().unwrap().delivered.is_empty());
    }

    #[tokio::test]
    async fn lost_smtp_result_after_data_is_unconfirmed() {
        let (port, seen) = fake_smtp_with_data_reply("", None).await;
        let err = send(port, "to@example.org", &[]).await.err().unwrap();
        assert!(err.is::<super::UnconfirmedDelivery>(), "{err:#}");
        assert_eq!(seen.lock().unwrap().delivered.len(), 1);
    }

    #[tokio::test]
    async fn temporary_smtp_rejection_after_data_is_retryable() {
        let (port, _) = fake_smtp_with_data_reply("", Some(b"451 temporary failure\r\n")).await;
        let err = send(port, "to@example.org", &[]).await.err().unwrap();
        assert!(err.is::<super::RetryableConnection>(), "{err:#}");
    }

    #[tokio::test]
    async fn every_copy_goes_out_over_one_connection() {
        let (port, seen) = fake_smtp("nobody@example.org").await;
        let sent = send(port, "to@example.org", &["b@example.org", "c@example.org"])
            .await
            .unwrap();
        assert!(sent.undelivered.is_empty());
        let seen = seen.lock().unwrap();
        assert_eq!(seen.connections, 1);
        assert_eq!(
            seen.delivered,
            vec![
                vec!["to@example.org".to_string()],
                vec!["b@example.org".to_string()],
                vec!["c@example.org".to_string()],
            ]
        );
    }

    // A Bcc copy the server took without confirming may have arrived: it is
    // reported apart from refused copies, so nobody resends it as undelivered.
    #[tokio::test]
    async fn a_bcc_lost_after_data_is_unconfirmed_not_undelivered() {
        let (port, seen) = fake_smtp_dropping("", Some(b"250 queued\r\n"), "b@example.org").await;
        let sent = send(port, "to@example.org", &["b@example.org", "c@example.org"])
            .await
            .unwrap();
        assert!(sent.undelivered.is_empty());
        assert_eq!(sent.unconfirmed, vec!["b@example.org".to_string()]);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.connections, 2);
        assert_eq!(
            seen.delivered.last().unwrap(),
            &vec!["c@example.org".to_string()]
        );
    }

    // To/Cc already have the mail: a refused Bcc must not fail the send (a
    // retry would deliver it twice and skip the Sent copy), and later Bcc
    // recipients still get theirs.
    #[tokio::test]
    async fn a_refused_bcc_is_reported_and_the_rest_still_go_out() {
        let (port, seen) = fake_smtp("b@example.org").await;
        let sent = send(port, "to@example.org", &["b@example.org", "c@example.org"])
            .await
            .unwrap();
        assert_eq!(sent.undelivered, vec!["b@example.org".to_string()]);
        assert!(!sent.raw.is_empty());
        let seen = seen.lock().unwrap();
        assert_eq!(
            seen.delivered,
            vec![
                vec!["to@example.org".to_string()],
                vec!["c@example.org".to_string()],
            ]
        );
    }

    // The To/Cc copy goes first: when it is refused nothing has gone out, so
    // the send fails (a retry is clean) instead of reaching only the Bcc.
    #[tokio::test]
    async fn a_refused_to_copy_fails_before_any_bcc_goes_out() {
        let (port, seen) = fake_smtp("to@example.org").await;
        assert!(
            send(port, "to@example.org", &["b@example.org"])
                .await
                .is_err()
        );
        assert!(seen.lock().unwrap().delivered.is_empty());
    }

    #[tokio::test]
    async fn nothing_delivered_is_an_error() {
        let (port, _seen) = fake_smtp("to@example.org").await;
        assert!(send(port, "to@example.org", &[]).await.is_err());
    }
}
