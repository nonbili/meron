//! SMTP submission and IMAP draft operations used by scheduled mail and the sidecar.

use anyhow::{Context, Result};
use serde_json::Value;
use std::sync::Arc;

use super::{Engine, append_to_drafts, scheduled};
use crate::{imap, openpgp, smtp, store};

/// A message accepted by SMTP. The host can file the Sent copy separately.
pub struct SentMessage {
    pub account: String,
    pub raw: Vec<u8>,
    pub undelivered: Vec<String>,
    /// Addresses whose copy may have arrived unconfirmed (see
    /// `smtp::EncryptedSend::unconfirmed`): not to be resent as undelivered.
    pub unconfirmed: Vec<String>,
}

pub(super) fn opt_attachments(params: &Value) -> anyhow::Result<Vec<smtp::AttachmentInput>> {
    match params.get("attachments") {
        Some(Value::Array(arr)) => arr
            .iter()
            .map(|val| {
                serde_json::from_value::<smtp::AttachmentInput>(val.clone())
                    .map_err(|err| anyhow::anyhow!("invalid attachment: {err}"))
            })
            .collect(),
        Some(Value::Null) | None => Ok(Vec::new()),
        Some(_) => Err(anyhow::anyhow!("attachments must be an array")),
    }
}

pub(super) fn req_str(params: &Value, key: &str) -> anyhow::Result<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("missing string param: {key}"))
}

fn resolve_send_from(
    engine: &Arc<Engine>,
    account: &str,
    creds: &imap::Creds,
    requested_from: &str,
) -> anyhow::Result<(String, String)> {
    let db = engine.db.lock().unwrap();
    store::resolve_send_from(&db, account, &creds.user, requested_from)
}

/// How a message goes out: the credentials of the SMTP server that submits
/// it, and that server's name when it is not the sending account's own.
pub struct SendTransport {
    pub creds: imap::Creds,
    pub foreign: Option<String>,
}

impl SendTransport {
    /// A send error, with a certificate refusal from a server that is not the
    /// account's own stated plainly. Left tagged, the UI would offer to trust
    /// the account's own server and pin its certificate on the account, which
    /// is neither the server that refused nor one the pin would reach.
    pub fn own_error(&self, err: anyhow::Error) -> anyhow::Error {
        let Some(host) = &self.foreign else {
            return err;
        };
        match err.downcast_ref::<crate::tls::UntrustedCertificate>() {
            Some(untrusted) => anyhow::anyhow!(
                "{host}'s certificate can't be verified ({}), so Meron won't send through it",
                untrusted.detail()
            ),
            None => err,
        }
    }
}

/// How mail `account` sends from `from_addr` is submitted (see
/// [`store::Alias`]): through the account its alias is linked to, the alias's
/// own server, or else with `creds`, the account's own.
pub async fn transport_creds(
    engine: &Arc<Engine>,
    account: &str,
    creds: imap::Creds,
    from_addr: &str,
) -> Result<SendTransport> {
    let transport = store::alias_transport(&engine.db.lock().unwrap(), account, from_addr)?;
    match transport {
        None => Ok(SendTransport {
            creds,
            foreign: None,
        }),
        Some(store::AliasTransport::Account(via)) => {
            let linked = engine
                .ensure_valid_creds(&via)
                .await
                .with_context(|| format!("{from_addr} sends through another account"))?;
            let signed_in = if linked.is_oauth() {
                linked
                    .access_token
                    .as_deref()
                    .is_some_and(|t| !t.is_empty())
            } else {
                !linked.password.is_empty()
            };
            if linked.auth_rejected() || !signed_in {
                anyhow::bail!(
                    "{from_addr} sends through another account, which needs reconnecting: {via}"
                );
            }
            let host = if linked.smtp_host.is_empty() {
                linked.host.clone()
            } else {
                linked.smtp_host.clone()
            };
            Ok(SendTransport {
                creds: linked,
                foreign: Some(host),
            })
        }
        Some(store::AliasTransport::Smtp(smtp)) => {
            let password = {
                let db = engine.db.lock().unwrap();
                engine
                    .host
                    .load_secret(
                        &db,
                        &store::alias_smtp_secret_key(account, from_addr, &smtp),
                    )
                    .password
            };
            if !smtp.user.is_empty() && password.is_empty() {
                anyhow::bail!(
                    "{from_addr} sends through {}, whose password isn't saved on this device: enter it in the alias's settings",
                    smtp.host
                );
            }
            Ok(SendTransport {
                foreign: Some(smtp.host.clone()),
                creds: alias_smtp_creds(creds, &smtp, password),
            })
        }
    }
}

/// `creds` (an account's, for its proxy choice) pointed at an alias's own
/// submission server and login.
pub(crate) fn alias_smtp_creds(
    mut creds: imap::Creds,
    smtp: &store::AliasSmtp,
    password: String,
) -> imap::Creds {
    creds.smtp_host = smtp.host.clone();
    creds.smtp_port = smtp.port;
    creds.smtp_tls = smtp.security == "tls";
    creds.smtp_starttls = smtp.security == "starttls";
    creds.smtp_cert_pin = None;
    // Nor the one accepted for the account's IMAP server, which would count for
    // a submission server of the same name (`Creds::smtp_pin`).
    creds.cert_pin = None;
    creds.user = smtp.user.clone();
    creds.password = password;
    creds.auth_type = "password".to_string();
    creds.access_token = None;
    creds.refresh_token = None;
    creds.rejected_grant = None;
    creds
}

/// How long saving an alias's SMTP server waits for the sign-in.
const ALIAS_SMTP_CHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// The password to sign in to an alias's server `smtp` with: the one typed,
/// or with none typed, the one `saved` for exactly the same server, port,
/// security and login (`stored`), and otherwise none.
fn alias_smtp_password(
    stored: Option<&store::AliasSmtp>,
    smtp: &store::AliasSmtp,
    typed: &str,
    saved: String,
) -> String {
    if typed.is_empty() && stored == Some(smtp) {
        saved
    } else {
        typed.to_string()
    }
}

/// Give an alias of `account` its own SMTP server, after logging in to it with
/// `password`, or take the server away (`smtp` of `None`). An empty password
/// keeps the saved one, but only when nothing else changed either: a password
/// never goes to a server, or over a connection, it wasn't saved for. A server
/// with a login needs a password: an empty one would skip AUTH, so the check
/// would pass for any server that answers.
pub async fn set_alias_smtp(
    engine: &Arc<Engine>,
    account: &str,
    email: &str,
    smtp: Option<store::AliasSmtp>,
    password: &str,
) -> Result<()> {
    let (stored, saved) = {
        let db = engine.db.lock().unwrap();
        let stored = store::account_aliases(&db, account)?
            .into_iter()
            .find(|alias| alias.email.trim().eq_ignore_ascii_case(email.trim()))
            .ok_or_else(|| anyhow::anyhow!("{email} is not an alias of this account"))?
            .smtp
            .and_then(store::AliasSmtp::normalized);
        let saved = stored.as_ref().map(|old| {
            let key = store::alias_smtp_secret_key(account, email, old);
            (key.clone(), engine.host.load_secret(&db, &key).password)
        });
        (stored, saved)
    };
    let (old_key, saved_password) = saved.unzip();
    let Some(smtp) = smtp.and_then(store::AliasSmtp::normalized) else {
        let db = engine.db.lock().unwrap();
        store::set_alias_smtp(&db, account, email, None)?;
        if let Some(key) = old_key {
            engine.host.delete_secret(&db, &key)?;
        }
        return Ok(());
    };
    let password = alias_smtp_password(
        stored.as_ref(),
        &smtp,
        password,
        saved_password.unwrap_or_default(),
    );
    if !smtp.user.is_empty() && password.is_empty() {
        anyhow::bail!("enter the password for {} on {}", smtp.user, smtp.host);
    }
    // The account's own credentials only lend their proxy choice, so the
    // in-memory copy will do: nothing here may refresh a token over the
    // network, as the sign-in has to fit inside the bridge's timeout.
    let creds = match engine.accounts.lock().await.get(account).cloned() {
        Some(creds) => creds,
        None => anyhow::bail!("account not found: {account}"),
    };
    let creds = alias_smtp_creds(creds, &smtp, password.clone());
    // Inside the bridge's 75s for `account.setAliasSmtp` with the secret
    // store's read and write around it: a check that outlived the bridge
    // would save a server the form had already reported failed.
    let checked = SendTransport {
        creds,
        foreign: Some(smtp.host.clone()),
    };
    tokio::time::timeout(ALIAS_SMTP_CHECK_TIMEOUT, smtp::check_login(&checked.creds))
        .await
        .map_err(|_| anyhow::anyhow!("{} took too long to answer", smtp.host))?
        .map_err(|err| checked.own_error(err))
        .with_context(|| format!("couldn't sign in to {}", smtp.host))?;
    let key = store::alias_smtp_secret_key(account, email, &smtp);
    let db = engine.db.lock().unwrap();
    engine.host.store_secret(
        &db,
        &key,
        &crate::secrets::Secrets {
            password,
            ..Default::default()
        },
    )?;
    // The alias can be removed while the sign-in above runs: its password
    // must not then stay behind with nothing pointing at it.
    if !store::set_alias_smtp(&db, account, email, Some(smtp))? {
        let _ = engine.host.delete_secret(&db, &key);
        anyhow::bail!("{email} is not an alias of this account");
    }
    if let Some(old) = old_key.filter(|old| *old != key) {
        let _ = engine.host.delete_secret(&db, &old);
    }
    Ok(())
}

/// Whether a send or draft is encrypted (`openpgp::outgoing::protection`),
/// and whether only because it answers encrypted mail (nothing was asked).
fn reply_protection(
    engine: &Arc<Engine>,
    p: &Value,
    account: &str,
    in_reply_to: &str,
) -> anyhow::Result<(bool, bool)> {
    let encrypt = p.get("encrypt").and_then(Value::as_bool).unwrap_or(false);
    let plain = p.get("plain").and_then(Value::as_bool).unwrap_or(false);
    openpgp::store::reply_protection(
        &engine.db.lock().unwrap(),
        account,
        in_reply_to,
        encrypt,
        plain,
    )
}

/// Submit through the account's SMTP server. The result keeps SMTP errors
/// intact so scheduled mail can distinguish rejection from uncertain delivery.
pub async fn send_message(engine: &Arc<Engine>, p: &Value) -> Result<SentMessage> {
    req_str(p, "account")?;
    req_str(p, "to")?;
    let attachments = opt_attachments(p)?;
    send_message_checked(engine, p, attachments, &|_| Ok(())).await
}

/// What a host asks of the account's credentials, once they are fresh,
/// before anything is sent with them.
pub type CredsCheck<'a> = &'a (dyn Fn(&imap::Creds) -> Result<()> + Send + Sync);

/// [`send_message`] with `attachments` read already (not from `p`), asking
/// `check_creds` of the account's credentials once they are fresh, before the
/// message is built or sent.
pub async fn send_message_checked(
    engine: &Arc<Engine>,
    p: &Value,
    attachments: Vec<smtp::AttachmentInput>,
    check_creds: CredsCheck<'_>,
) -> Result<SentMessage> {
    let account = req_str(p, "account")?;
    let to = req_str(p, "to")?;
    let cc = req_str(p, "cc").unwrap_or_default();
    let bcc = req_str(p, "bcc").unwrap_or_default();
    let subject = req_str(p, "subject").unwrap_or_default();
    let body = req_str(p, "body").unwrap_or_default();
    let html = req_str(p, "html").unwrap_or_default();
    let in_reply_to = req_str(p, "in_reply_to").unwrap_or_default();
    let references = req_str(p, "references").unwrap_or_default();
    let reply_to = req_str(p, "reply_to").unwrap_or_default();
    // Client-generated Message-ID so the optimistic bubble and a quick
    // follow-up reply share the id the Sent copy will carry.
    let message_id = req_str(p, "message_id").unwrap_or_default();
    let requested_from = req_str(p, "from").unwrap_or_default();
    // End-to-end encryption is decided in the composer; here it is
    // enforced: an encrypted send never goes out unencrypted, and a reply
    // to encrypted mail is encrypted unless the caller explicitly asked
    // for plain (MCP, or a composer path that lost the flag).
    let (encrypt, implicit) = reply_protection(engine, p, &account, &in_reply_to)?;
    let creds = engine.ensure_valid_creds(&account).await?;
    check_creds(&creds)?;
    let (from_addr, sender_name) = resolve_send_from(engine, &account, &creds, &requested_from)?;
    let transport = transport_creds(engine, &account, creds, &from_addr).await?;
    let creds = &transport.creds;
    let ring = openpgp::keyring::current();
    let mut undelivered = Vec::new();
    let mut unconfirmed = Vec::new();
    let raw = if encrypt {
        // The composer confirmed the recipient keys when it queued the
        // message. A later key change needs a fresh review in Drafts.
        scheduled::check_recipient_keys(&ring, p)?;
        let keys = openpgp::outgoing::resolve(&ring, &account, &from_addr, &to, &cc, &bcc)
            .map_err(|err| {
                if implicit {
                    anyhow::anyhow!(
                        "this replies to encrypted mail, so it can only be sent encrypted: {err:#}"
                    )
                } else {
                    err
                }
            })?;
        let sent = smtp::send_encrypted(
            creds,
            &from_addr,
            &sender_name,
            &to,
            &cc,
            &bcc,
            &subject,
            &body,
            &html,
            &attachments,
            &in_reply_to,
            &references,
            &reply_to,
            &message_id,
            &keys,
        )
        .await
        .map_err(|err| transport.own_error(err))?;
        // The keys it went to are now the ones the composer compares
        // against. The mail is out: a failure here only
        // means the next send asks again.
        let recipients: Vec<String> = [&to, &cc, &bcc]
            .iter()
            .flat_map(|field| openpgp::outgoing::split_recipients(field))
            .collect();
        let used = openpgp::outgoing::chosen_peer_keys(&ring, &recipients);
        if let Err(err) = openpgp::store::record_used(&engine.db.lock().unwrap(), &used) {
            crate::elog!("openpgp: couldn't record the keys used: {err:#}");
        }
        undelivered = sent.undelivered;
        unconfirmed = sent.unconfirmed;
        sent.raw
    } else {
        let extra: Vec<(&str, String)> =
            openpgp::outgoing::autocrypt_for(&ring, &account, &from_addr)
                .map(|v| vec![("Autocrypt", v)])
                .unwrap_or_default();
        let signer = openpgp::outgoing::plain_signer(
            &ring,
            &account,
            &from_addr,
            p.get("sign").and_then(Value::as_bool),
        )?;
        smtp::send(
            creds,
            &from_addr,
            &sender_name,
            &to,
            &cc,
            &bcc,
            &subject,
            &body,
            &html,
            &attachments,
            &in_reply_to,
            &references,
            &reply_to,
            &message_id,
            &extra,
            signer,
        )
        .await
        .map_err(|err| transport.own_error(err))?
    };
    mark_forwarded(engine, p, &account);
    Ok(SentMessage {
        account,
        raw,
        undelivered,
        unconfirmed,
    })
}

/// Mark the message `p` forwarded, if any, now that it went out from
/// `sent_from`. The mail is sent: a failure here must not say otherwise.
fn mark_forwarded(engine: &Arc<Engine>, p: &Value, sent_from: &str) {
    let forwards = req_str(p, "forwards").unwrap_or_default();
    if forwards.trim().is_empty() {
        return;
    }
    let account = req_str(p, "forwards_account").unwrap_or_default();
    let mark = |engine: &Engine, mirrored| {
        store::mark_forwarded(
            &engine.db.lock().unwrap(),
            &forwards,
            &account,
            sent_from,
            mirrored,
        )
    };
    let marked = || -> Result<()> {
        if account != store::LOCAL_ACCOUNT_ID {
            let holders = mark(engine, true)?;
            for holder in &holders {
                super::spawn_tag_push(engine, holder);
            }
            if !holders.is_empty() {
                return Ok(());
            }
        }
        // In local folders, or moved there while the forward was written.
        if engine.host.has_local_folders(engine)? {
            mark(&*engine.host.local_archive(engine)?, false)?;
        }
        Ok(())
    };
    if let Err(err) = marked() {
        crate::elog!("couldn't mark the message as forwarded: {err:#}");
    }
}

/// Header a saved draft carries to name the message it forwards, and the
/// account that is in (`<id> account`). Only ever written to and read from
/// drafts: sent mail doesn't carry it.
pub const DRAFT_FORWARDS_HEADER: &str = "X-Meron-Forwards";

/// The message a saved draft forwards.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DraftForwards {
    /// Its Message-ID, bare.
    pub message_id: String,
    /// The account it is in, empty when the draft doesn't say.
    pub account: String,
}

/// `built` (a draft) with the message it forwards recorded in its headers.
fn with_draft_forwards(built: Vec<u8>, forwards: &str, account: &str) -> Vec<u8> {
    // Anything else can't be a Message-ID, nor safely a header.
    let safe = |text: &str| {
        !text.is_empty() && text.len() <= 400 && text.bytes().all(|byte| byte.is_ascii_graphic())
    };
    let id = forwards.trim_matches([' ', '<', '>']);
    if !safe(id) {
        return built;
    }
    let account = if safe(account) { account } else { "" };
    let value = format!("<{id}> {account}");
    openpgp::outgoing::add_header(&built, DRAFT_FORWARDS_HEADER, value.trim_end())
}

/// The message a draft recorded it forwards ([`DRAFT_FORWARDS_HEADER`]).
pub fn draft_forwards(headers: &[mailparse::MailHeader<'_>]) -> Option<DraftForwards> {
    use mailparse::MailHeaderMap as _;
    let value = headers.get_first_value(DRAFT_FORWARDS_HEADER)?;
    let mut words = value.split_whitespace();
    let message_id = words.next()?.trim_matches(['<', '>']).to_string();
    (!message_id.is_empty()).then(|| DraftForwards {
        message_id,
        account: words.next().unwrap_or_default().to_string(),
    })
}

pub async fn save_draft(engine: &Arc<Engine>, p: &Value) -> Result<()> {
    let account = req_str(p, "account")?;
    // A draft that cannot be read is refused before the account is asked.
    let attachments = opt_attachments(p)?;
    let creds = engine.ensure_valid_creds(&account).await?;
    let raw = draft_message(engine, p, &attachments, &creds)?;
    // Stable per-draft Message-ID: each autosave reuses it so the IMAP
    // layer can find and prune the prior copy instead of piling up dups.
    let draft_id = req_str(p, "draft_id").unwrap_or_default();
    append_to_drafts(engine, &account, &raw, &draft_id).await?;
    Ok(())
}

/// The most the files of a draft may take together once files are added to
/// those it has, so that adding can't grow it without end.
const MAX_KEPT_ATTACHMENTS: u64 = 64 << 20;

/// How long reading the replaced draft may take.
const KEPT_DRAFT_BUDGET: std::time::Duration = std::time::Duration::from_secs(60);

/// Saves that read what they replace, one at a time: of two for one draft at
/// once, the later would otherwise miss the files the earlier added.
static KEEPING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// [`save_draft`] with the files of the saved draft it replaces put before
/// those in `p`. A draft whose files can't be read is left as it is.
pub async fn save_draft_keeping_attachments(engine: &Arc<Engine>, p: &mut Value) -> Result<()> {
    let _turn = KEEPING.lock().await;
    let account = req_str(p, "account")?;
    let draft_id = req_str(p, "draft_id").unwrap_or_default();
    if let Some(raw) = saved_draft(engine, &account, &draft_id).await? {
        let kept = crate::parse::draft_files(&raw, &openpgp::keyring::current())
            .context("can't keep the files of this draft")?;
        drop(raw);
        keep_files(p, kept)?;
    }
    save_draft(engine, p).await
}

/// The draft `draft_id` as it is in Drafts now; none when it isn't there.
async fn saved_draft(
    engine: &Arc<Engine>,
    account: &str,
    draft_id: &str,
) -> Result<Option<Vec<u8>>> {
    if draft_id.trim().is_empty() {
        return Ok(None);
    }
    engine
        .with_transfer_session(account, KEPT_DRAFT_BUDGET, |session| {
            let draft_id = draft_id.to_owned();
            Box::pin(async move {
                let drafts = imap::find_drafts_folder(session)
                    .await?
                    .context("no Drafts folder found")?;
                imap::fetch_draft(session, &drafts, &draft_id).await
            })
        })
        .await
}

/// Put the replaced draft's files before those in `p`, and keep the draft
/// encrypted if it was, unless the caller switched that off.
fn keep_files(p: &mut Value, kept: crate::parse::DraftFiles) -> Result<()> {
    let added = opt_attachments(p)?;
    if !added.is_empty() && !kept.files.is_empty() {
        let mut total = 0;
        for file in kept.files.iter().chain(&added) {
            total += file.size()?;
        }
        anyhow::ensure!(
            total <= MAX_KEPT_ATTACHMENTS,
            "the draft's files would be larger than {} MB together",
            MAX_KEPT_ATTACHMENTS >> 20
        );
    }
    let files: Vec<_> = kept.files.into_iter().chain(added).collect();
    p["attachments"] = serde_json::to_value(files)?;
    if kept.encrypted && !p.get("plain").and_then(Value::as_bool).unwrap_or(false) {
        p["encrypt"] = Value::Bool(true);
    }
    Ok(())
}

/// The draft `p` describes, with `attachments`, as it is kept in Drafts, sent
/// from an address of the account `creds` sign in to: built with its sign
/// switch, and encrypted to the account's own key when it is an encrypted
/// message's, answers encrypted mail, or replaces a draft saved encrypted.
pub fn draft_message(
    engine: &Arc<Engine>,
    p: &Value,
    attachments: &[smtp::AttachmentInput],
    creds: &imap::Creds,
) -> Result<Vec<u8>> {
    let account = req_str(p, "account")?;
    let to = req_str(p, "to").unwrap_or_default();
    let cc = req_str(p, "cc").unwrap_or_default();
    let bcc = req_str(p, "bcc").unwrap_or_default();
    let subject = req_str(p, "subject").unwrap_or_default();
    let body = req_str(p, "body").unwrap_or_default();
    let html = req_str(p, "html").unwrap_or_default();
    let in_reply_to = req_str(p, "in_reply_to").unwrap_or_default();
    let references = req_str(p, "references").unwrap_or_default();
    let reply_to = req_str(p, "reply_to").unwrap_or_default();
    let requested_from = req_str(p, "from").unwrap_or_default();
    let (from_addr, sender_name) = resolve_send_from(engine, &account, creds, &requested_from)?;
    let draft_id = req_str(p, "draft_id").unwrap_or_default();
    let raw = smtp::build_message(
        &sender_name,
        &from_addr,
        &to,
        &cc,
        &bcc,
        true,
        &subject,
        &body,
        &html,
        attachments,
        &in_reply_to,
        &references,
        &reply_to,
        &draft_id,
    )?;
    // The composer's sign switch travels with the draft, so a draft
    // reopened later is sent the way it was set.
    let raw = openpgp::outgoing::with_draft_sign(&raw, p.get("sign").and_then(Value::as_bool));
    let raw = with_draft_forwards(
        raw,
        &req_str(p, "forwards").unwrap_or_default(),
        &req_str(p, "forwards_account").unwrap_or_default(),
    );
    // A draft of an encrypted message is itself encrypted (to us
    // only), or its text would sit on the server in the clear. So is a
    // draft replying to encrypted mail that didn't say "plain"; that
    // needs only our own key, even with encryption turned off.
    let (mut encrypt, _) = reply_protection(engine, p, &account, &in_reply_to)?;
    // Replacing a draft that was saved encrypted keeps it encrypted
    // unless the caller switched encryption off ("plain"): a caller
    // that says nothing (an MCP update_draft) can't put its text, or
    // the decrypted text it may hold, on the server in the clear.
    let plain = p.get("plain").and_then(Value::as_bool).unwrap_or(false);
    if !encrypt && !plain && !draft_id.trim().is_empty() {
        let db = engine.db.lock().unwrap();
        encrypt = openpgp::store::answers_encrypted(&db, &account, &draft_id)?;
    }
    let raw = if encrypt {
        let ring = openpgp::keyring::current();
        let own = openpgp::outgoing::draft_key(&ring, &account, &from_addr)
            .context("can't save this draft encrypted: this account has no encryption key")?;
        let autocrypt = openpgp::autocrypt::header_value(
            &openpgp::outgoing::bare_addr(&from_addr),
            &own.public,
        )?;
        openpgp::outgoing::wrap(&raw, &[&own.public], &own.secret, &autocrypt)?
    } else {
        raw
    };
    Ok(raw)
}

pub async fn discard_draft(
    engine: &Arc<Engine>,
    account: &str,
    draft_id: &str,
    thread_key: Option<&str>,
) -> Result<usize> {
    if draft_id.trim().is_empty() {
        return Ok(0);
    }
    // The LIST that finds the folder changes nothing and is where a dead
    // pooled session gives out, so it preflights the delete that follows.
    let drafts_slot: Arc<std::sync::Mutex<Option<String>>> = Arc::new(std::sync::Mutex::new(None));
    let (drafts, deleted) = engine
        .with_preflighted_write_session(
            account,
            |session| {
                let slot = Arc::clone(&drafts_slot);
                Box::pin(async move {
                    let drafts = imap::find_drafts_folder(session)
                        .await?
                        .ok_or_else(|| anyhow::anyhow!("no Drafts folder found"))?;
                    *slot.lock().unwrap() = Some(drafts);
                    anyhow::Ok(())
                })
            },
            |session| {
                let draft_id = draft_id.to_owned();
                let slot = Arc::clone(&drafts_slot);
                Box::pin(async move {
                    let drafts = { slot.lock().unwrap().clone() }
                        .ok_or_else(|| anyhow::anyhow!("no Drafts folder found"))?;
                    let deleted = imap::discard_draft(session, &drafts, &draft_id).await?;
                    anyhow::Ok((drafts, deleted))
                })
            },
        )
        .await?;
    // Drop the locally cached copies too, or the discarded draft keeps
    // showing in the thread view until the next full Drafts sync.
    store::delete_draft_copies(&engine.db.lock().unwrap(), account, &drafts, draft_id, None)?;
    if let Some(thread_key) = thread_key {
        store::delete_quick_reply_drafts_in_thread(
            &engine.db.lock().unwrap(),
            account,
            &drafts,
            thread_key,
        )?;
    }
    Ok(deleted)
}

#[cfg(test)]
mod kept_file_tests {
    use super::*;
    use crate::parse::DraftFiles;
    use serde_json::json;

    fn file(filename: &str, size: usize) -> smtp::AttachmentInput {
        smtp::AttachmentInput {
            filename: filename.into(),
            data: "A".repeat(size / 3 * 4),
            ..Default::default()
        }
    }

    fn names(p: &Value) -> Vec<&str> {
        let files = p["attachments"].as_array().unwrap();
        files
            .iter()
            .map(|f| f["filename"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn kept_files_come_first_and_an_encrypted_draft_stays_so() {
        let kept = |encrypted| DraftFiles {
            files: vec![file("old.pdf", 3)],
            encrypted,
        };
        let mut p = json!({ "attachments": [{ "filename": "new.pdf", "mime": "", "data": "" }] });
        keep_files(&mut p, kept(false)).unwrap();
        assert_eq!(names(&p), ["old.pdf", "new.pdf"]);
        assert!(p.get("encrypt").is_none());

        let mut p = json!({ "attachments": null });
        keep_files(&mut p, kept(true)).unwrap();
        assert_eq!(names(&p), ["old.pdf"]);
        assert_eq!(p["encrypt"], true);

        let mut p = json!({ "plain": true });
        keep_files(&mut p, kept(true)).unwrap();
        assert!(p.get("encrypt").is_none());
    }

    #[test]
    fn files_are_added_up_to_a_limit_but_a_larger_draft_keeps_its_own() {
        let large = || DraftFiles {
            files: vec![file("large.zip", MAX_KEPT_ATTACHMENTS as usize + 3)],
            encrypted: false,
        };
        keep_files(&mut json!({}), large()).unwrap();
        let mut p = json!({ "attachments": [{ "filename": "new.pdf", "mime": "", "data": "" }] });
        let err = keep_files(&mut p, large()).unwrap_err().to_string();
        assert!(err.contains("64 MB"), "{err}");
    }
}

#[cfg(test)]
mod alias_smtp_tests {
    use super::*;

    fn server(host: &str, security: &str, user: &str) -> store::AliasSmtp {
        store::AliasSmtp {
            host: host.into(),
            port: 587,
            security: security.into(),
            user: user.into(),
        }
    }

    /// A certificate the alias's server (or the linked account's) refuses must
    /// not reach the UI tagged: it would offer to trust, and pin on the
    /// account, the account's own server instead.
    #[test]
    fn a_refused_certificate_from_another_server_is_reported_plainly() {
        let refused = || {
            let err = crate::tls::UntrustedCertificate::from_io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer),
            ));
            err.context(format!(
                "{}: unknown issuer",
                crate::tls::UNTRUSTED_SMTP_CERT_MARKER
            ))
        };
        let transport = |foreign: Option<&str>| SendTransport {
            creds: imap::Creds {
                host: String::new(),
                port: 0,
                user: String::new(),
                password: String::new(),
                tls: true,
                starttls: false,
                smtp_host: String::new(),
                smtp_port: 0,
                smtp_tls: true,
                smtp_starttls: false,
                auth_type: "password".into(),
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
            },
            foreign: foreign.map(str::to_string),
        };
        let plain = format!(
            "{:#}",
            transport(Some("relay.example.org")).own_error(refused())
        );
        assert!(
            !plain.contains(crate::tls::UNTRUSTED_CERT_MARKER),
            "{plain}"
        );
        assert!(plain.contains("relay.example.org"), "{plain}");
        // The account's own server keeps the tag, and its trust prompt.
        let own = format!("{:#}", transport(None).own_error(refused()));
        assert!(
            own.contains(crate::tls::UNTRUSTED_SMTP_CERT_MARKER),
            "{own}"
        );
        // Anything else passes through unchanged.
        let other = transport(Some("relay.example.org")).own_error(anyhow::anyhow!("smtp auth"));
        assert_eq!(other.to_string(), "smtp auth");
    }

    #[test]
    fn a_saved_password_goes_only_to_the_server_it_was_saved_for() {
        let saved = server("smtp.relay.example", "starttls", "news");
        let reuse = |next: &store::AliasSmtp, typed: &str| {
            alias_smtp_password(Some(&saved), next, typed, "secret".into())
        };
        assert_eq!(reuse(&saved, ""), "secret");
        assert_eq!(reuse(&saved, "typed"), "typed");
        assert_eq!(
            reuse(&server("smtp.evil.example", "starttls", "news"), ""),
            ""
        );
        assert_eq!(reuse(&server("smtp.relay.example", "none", "news"), ""), "");
        assert_eq!(
            reuse(&server("smtp.relay.example", "starttls", "other"), ""),
            ""
        );
        let mut port = saved.clone();
        port.port = 2525;
        assert_eq!(reuse(&port, ""), "");
        assert_eq!(alias_smtp_password(None, &saved, "", "secret".into()), "");
    }

    #[test]
    fn an_alias_server_replaces_the_accounts_submission_and_login() {
        let creds = imap::Creds {
            host: "imap.gmail.com".into(),
            port: 993,
            user: "archive@example.net".into(),
            password: String::new(),
            tls: true,
            starttls: false,
            smtp_host: "smtp.gmail.com".into(),
            smtp_port: 587,
            smtp_tls: false,
            smtp_starttls: true,
            auth_type: "gmail_oauth".into(),
            access_token: Some("token".into()),
            refresh_token: Some("refresh".into()),
            token_expires_at: 0,
            oauth_client_id: String::new(),
            oauth_client_secret: String::new(),
            oauth_token_url: String::new(),
            oauth_scope: String::new(),
            proxy: crate::proxy::ProxyChoice::Direct,
            cert_pin: None,
            smtp_cert_pin: Some("pin".into()),
            rejected_grant: None,
        };
        let out = alias_smtp_creds(
            creds,
            &server("smtp.relay.example", "tls", "news"),
            "pw".into(),
        );
        assert_eq!(out.smtp_host, "smtp.relay.example");
        assert!(out.smtp_tls && !out.smtp_starttls);
        assert_eq!((out.user.as_str(), out.password.as_str()), ("news", "pw"));
        assert_eq!(out.auth_type, "password");
        assert!(out.access_token.is_none() && out.smtp_pin().is_none());
    }

    #[test]
    fn a_certificate_accepted_for_imap_counts_for_smtp_on_the_same_host() {
        let mut creds = imap::Creds {
            host: "mail.example".into(),
            port: 993,
            user: "a".into(),
            password: String::new(),
            tls: true,
            starttls: false,
            smtp_host: "Mail.example".into(),
            smtp_port: 465,
            smtp_tls: true,
            smtp_starttls: false,
            auth_type: "password".into(),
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
        };
        assert_eq!(creds.smtp_pin(), None);
        creds.cert_pin = Some("imap".into());
        assert_eq!(creds.smtp_pin(), Some("imap"));
        // Its own comes first, and another host's certificate says nothing.
        creds.smtp_cert_pin = Some("smtp".into());
        assert_eq!(creds.smtp_pin(), Some("smtp"));
        creds.smtp_cert_pin = None;
        creds.smtp_host = "smtp.example".into();
        assert_eq!(creds.smtp_pin(), None);
    }
}

#[cfg(test)]
mod draft_forwards_tests {
    use super::*;

    const DRAFT: &[u8] = b"Subject: Fwd: Greenhouse\r\n\r\nSee below.\r\n";

    fn reopened(raw: &[u8]) -> Option<(String, String)> {
        crate::parse::parse_message(raw, None)
            .draft_forwards
            .map(|forwards| (forwards.message_id, forwards.account))
    }

    #[test]
    fn a_draft_remembers_what_it_forwards() {
        for (account, kept) in [
            ("grace@example.org", "grace@example.org"),
            ("", ""),
            ("a b\r\nBcc: kai@example.net", ""),
        ] {
            let raw = with_draft_forwards(DRAFT.to_vec(), "<m10@example.com>", account);
            let expected = ("m10@example.com".to_string(), kept.to_string());
            assert_eq!(reopened(&raw), Some(expected));
        }
        assert_eq!(reopened(DRAFT), None);
    }

    #[test]
    fn only_a_message_id_becomes_a_header() {
        for id in ["", " <> ", "m@x\r\nBcc: kai@example.net", "a b@x"] {
            assert_eq!(
                with_draft_forwards(DRAFT.to_vec(), id, "a"),
                DRAFT,
                "{id:?}"
            );
        }
    }
}
