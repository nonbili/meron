//! Durable scheduled mail shared by desktop and hosts that process due work on demand.

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::future::Future;
use std::sync::{Arc, Mutex};

use super::{
    Engine,
    outgoing::{SentMessage, discard_draft, opt_attachments, req_str, save_draft, send_message},
};
use crate::{mail_model::allocate_message_id, openpgp, smtp};

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn future_time(params: &Value) -> Result<i64> {
    params["send_at"]
        .as_i64()
        .filter(|&time| time > now())
        .context("choose a future send time")
}

fn recipient_keys(ring: &openpgp::keyring::Keyring, payload: &Value) -> Value {
    let recipients = ["to", "cc", "bcc"]
        .into_iter()
        .filter_map(|field| payload[field].as_str())
        .flat_map(openpgp::outgoing::split_recipients)
        .collect::<Vec<_>>();
    json!(openpgp::outgoing::chosen_peer_keys(ring, &recipients))
}

pub(super) fn check_recipient_keys(
    ring: &openpgp::keyring::Keyring,
    payload: &Value,
) -> Result<()> {
    if let Some(expected) = payload.get("scheduled_peer_keys") {
        anyhow::ensure!(
            *expected == recipient_keys(ring, payload),
            "recipient encryption keys changed; return the message to Drafts to review them"
        );
    }
    Ok(())
}

fn recover(db: &Connection) -> Result<()> {
    db.execute(
        "UPDATE scheduled_mail SET status = 'uncertain', detail = ''
         WHERE status = 'sending'",
        [],
    )?;
    db.execute(
        "UPDATE scheduled_mail SET status = 'cancelled', detail = ''
         WHERE status = 'cancelling'",
        [],
    )?;
    // Sent, but the process ended before the host learned whether the copy
    // reached Sent. The message went out either way; say what is unknown.
    db.execute(
        "UPDATE scheduled_mail SET status = 'unsaved', detail = ?1
         WHERE status = 'filing'",
        [UNFILED_ON_EXIT],
    )?;
    Ok(())
}

const UNFILED_ON_EXIT: &str = "Meron closed before it could confirm the copy in Sent";

/// A scheduled message that just went out, for the host to file in Sent and
/// announce. Report the filing's outcome with [`filed`].
pub struct ScheduledSent {
    pub id: String,
    pub subject: String,
    pub to: String,
    pub sent_at: i64,
    pub message: SentMessage,
}

/// Record whether a sent message's copy reached Sent. A filed message leaves
/// the queue; one that didn't stays, so the user learns it is missing there.
pub fn filed(engine: &Engine, id: &str, result: Result<(), String>) -> Result<()> {
    record_filing(&engine.db.lock().unwrap(), id, result)
}

fn record_filing(db: &Connection, id: &str, result: Result<(), String>) -> Result<()> {
    match result {
        Ok(()) => db.execute(
            "DELETE FROM scheduled_mail WHERE id = ?1 AND status = 'filing'",
            [id],
        )?,
        Err(err) => {
            db.execute(
                "UPDATE scheduled_mail SET status = 'unsaved', detail = ?2
                 WHERE id = ?1 AND status = 'filing'",
                params![id, err],
            )?;
            // A partial send already waits for the user; add what else went wrong.
            db.execute(
                "UPDATE scheduled_mail SET detail = detail || char(10) || ?2
                 WHERE id = ?1 AND status = 'partial'",
                params![id, format!("Not saved to Sent: {err}")],
            )?
        }
    };
    Ok(())
}

// If a host drops an in-flight future while the app remains open, the
// message must not stay stuck or be submitted again automatically.
struct ClaimGuard<'a> {
    db: &'a Mutex<Connection>,
    id: &'a str,
    claimed: &'static str,
    interrupted: Option<&'static str>,
}

impl<'a> ClaimGuard<'a> {
    fn new(
        db: &'a Mutex<Connection>,
        id: &'a str,
        claimed: &'static str,
        interrupted: &'static str,
    ) -> Self {
        Self {
            db,
            id,
            claimed,
            interrupted: Some(interrupted),
        }
    }

    fn finish(&mut self) {
        self.interrupted = None;
    }
}

impl Drop for ClaimGuard<'_> {
    fn drop(&mut self) {
        if let Some(interrupted) = self.interrupted {
            let db = self
                .db
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Err(err) = db.execute(
                "UPDATE scheduled_mail SET status = ?2, detail = '', retry_at = 0
                 WHERE id = ?1 AND status = ?3",
                params![self.id, interrupted, self.claimed],
            ) {
                crate::elog!("scheduled mail interruption: {err:#}");
            }
        }
    }
}

fn claim_due(
    db: &Connection,
    time: i64,
    accounts: Option<&str>,
) -> Result<Option<(String, String, u32)>> {
    Ok(db.query_row(
        "UPDATE scheduled_mail SET status = 'sending', detail = '' WHERE id = (
             SELECT id FROM scheduled_mail WHERE status = 'queued' AND send_at <= ?1 AND retry_at <= ?1
             AND (?2 IS NULL OR account IN (SELECT value FROM json_each(?2)))
             ORDER BY send_at, id LIMIT 1
         ) RETURNING id, payload, retry_count",
        params![time, accounts],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).optional()?)
}

/// Recover work left by a previous process. The host must call this once at
/// queue startup, before allowing any worker or composer to access the queue.
pub fn recover_interrupted(engine: &Engine) -> Result<()> {
    recover(&engine.db.lock().unwrap())
}

/// The earliest Unix timestamp when the host should run pending queue work.
/// A value at or before the current time means the host can run it now.
pub fn next_pending_at(engine: &Engine) -> Result<Option<i64>> {
    Ok(engine.db.lock().unwrap().query_row(
        "SELECT min(due) FROM (
             SELECT max(send_at, retry_at) AS due FROM scheduled_mail WHERE status = 'queued'
             UNION ALL
             SELECT retry_at FROM scheduled_draft_cleanup
         )",
        [],
        |row| row.get(0),
    )?)
}

/// Accounts whose credentials the mobile host may need to refresh before a run.
pub(crate) fn due_accounts(engine: &Engine) -> Result<Vec<String>> {
    let db = engine.db.lock().unwrap();
    let mut stmt = db.prepare(
        "SELECT account FROM scheduled_mail
           WHERE status = 'queued' AND send_at <= ?1 AND retry_at <= ?1
         UNION
         SELECT account FROM scheduled_draft_cleanup WHERE retry_at <= ?1",
    )?;
    Ok(stmt
        .query_map([now()], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn needs_attention(engine: &Engine) -> Result<bool> {
    Ok(engine.db.lock().unwrap().query_row(
        "SELECT EXISTS(SELECT 1 FROM scheduled_mail
         WHERE status IN ('failed', 'uncertain', 'partial', 'cancelled', 'orphaned', 'unsaved'))",
        [],
        |row| row.get(0),
    )?)
}

/// Process messages that are due. Database claims prevent concurrent callers
/// from submitting the same message. Sent filing and notifications belong to
/// the host and cannot make a successful SMTP submission eligible for retry.
/// Hosts that refresh platform-managed credentials can restrict a run to the
/// accounts they prepared.
pub async fn send_due<F: Future<Output = ()>>(
    engine: &Arc<Engine>,
    accounts: Option<&[String]>,
    mut on_sent: impl FnMut(ScheduledSent),
    mut on_change: impl FnMut() -> F,
) -> Result<()> {
    while send_next_due(engine, accounts, &mut on_sent, &mut on_change).await? {}
    Ok(())
}

/// Process the message that is due first, if any is, and report whether one
/// was. For a host that may close between messages.
pub async fn send_next_due<F: Future<Output = ()>>(
    engine: &Arc<Engine>,
    accounts: Option<&[String]>,
    on_sent: &mut impl FnMut(ScheduledSent),
    on_change: &mut impl FnMut() -> F,
) -> Result<bool> {
    let accounts = accounts.map(serde_json::to_string).transpose()?;
    let claimed = claim_due(&engine.db.lock().unwrap(), now(), accounts.as_deref())?;
    let Some((id, payload, retry_count)) = claimed else {
        return Ok(false);
    };
    let mut claim = ClaimGuard::new(&engine.db, &id, "sending", "uncertain");
    let payload: Value = match serde_json::from_str(&payload) {
        Ok(payload) => payload,
        Err(err) => {
            finish(
                &engine.db.lock().unwrap(),
                &id,
                "failed",
                &err.to_string(),
                0,
            )?;
            claim.finish();
            on_change().await;
            return Ok(true);
        }
    };
    let result = send_message(engine, &payload).await;
    match result {
        Ok(sent) => {
            // Kept, at the time it actually went out, until the host files
            // it in Sent (see `filed`): a missing copy is the user's to know.
            let sent_at = now();
            let detail = partial_detail(&sent.undelivered, &sent.unconfirmed);
            let status = if detail.is_empty() {
                "filing"
            } else {
                "partial"
            };
            engine.db.lock().unwrap().execute(
                "UPDATE scheduled_mail SET status = ?2, detail = ?3, send_at = ?4, retry_at = 0
                 WHERE id = ?1",
                params![id, status, detail, sent_at],
            )?;
            on_sent(ScheduledSent {
                id: id.clone(),
                subject: payload["subject"].as_str().unwrap_or_default().to_owned(),
                to: payload["to"].as_str().unwrap_or_default().to_owned(),
                sent_at,
                message: sent,
            });
        }
        Err(err) => {
            let db = engine.db.lock().unwrap();
            let (status, retry_at) = if err.is::<smtp::UnconfirmedDelivery>() {
                ("uncertain", 0)
            } else if retryable(&err, retry_count) {
                ("queued", now() + retry_delay(retry_count))
            } else {
                ("failed", 0)
            };
            db.execute(
                "UPDATE scheduled_mail SET status = ?2, detail = ?3, retry_at = ?4,
                         retry_count = min(retry_count + 1, 5)
                     WHERE id = ?1 AND status = 'sending'",
                params![id, status, format!("{err:#}"), retry_at],
            )?;
        }
    }
    claim.finish();
    on_change().await;
    Ok(true)
}

/// Who a partly delivered message missed, apart from who may have it
/// already: resending to those could deliver it twice.
fn partial_detail(undelivered: &[String], unconfirmed: &[String]) -> String {
    let mut lines = Vec::new();
    if !undelivered.is_empty() {
        lines.push(format!("Not delivered to {}", undelivered.join(", ")));
    }
    if !unconfirmed.is_empty() {
        lines.push(format!(
            "Delivery to {} could not be confirmed; they may already have it, so sending it again could give them a duplicate",
            unconfirmed.join(", ")
        ));
    }
    lines.join("\n")
}

fn retry_delay(retry_count: u32) -> i64 {
    (30 * 2_i64.pow(retry_count.min(5))).min(15 * 60)
}

fn retryable(err: &anyhow::Error, retry_count: u32) -> bool {
    let certificate_rejected = err.is::<crate::tls::UntrustedCertificate>()
        || err.chain().any(|cause| {
            matches!(
                cause.downcast_ref::<rustls::Error>(),
                Some(rustls::Error::InvalidCertificate(_))
            ) || match cause.downcast_ref::<ureq::Error>() {
                Some(ureq::Error::Rustls(rustls::Error::InvalidCertificate(_))) => true,
                // ureq's TLS stream may complete its handshake during I/O.
                Some(ureq::Error::Io(err)) => crate::tls::is_cert_error(err),
                _ => false,
            }
        });
    if certificate_rejected {
        // A captive portal may go away after sign-in. Stop after a short
        // grace period so a persistent trust failure requires user action.
        return retry_count < 2;
    }
    err.is::<smtp::RetryableConnection>()
        || err.is::<crate::imap::OAuthRefreshUnavailable>()
        || err
            .chain()
            .any(|cause| match cause.downcast_ref::<ureq::Error>() {
                Some(ureq::Error::Io(err)) => crate::imap::retryable_connection_io(err),
                Some(
                    ureq::Error::Timeout(_)
                    | ureq::Error::HostNotFound
                    | ureq::Error::ConnectionFailed,
                ) => true,
                _ => false,
            })
}

fn insert_scheduled(
    db: &Connection,
    id: &str,
    time: i64,
    account: &str,
    recipients: &str,
    subject: &str,
    payload: &str,
    source_draft: &str,
) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    let changed = tx.execute(
        "INSERT INTO scheduled_mail(id, send_at, account, recipients, subject, payload)
         SELECT ?1, ?2, id, ?4, ?5, ?6 FROM accounts WHERE id = ?3 AND engine = 'mail'
         ON CONFLICT(id) DO NOTHING",
        params![id, time, account, recipients, subject, payload],
    )?;
    anyhow::ensure!(
        changed == 1,
        "this draft is already scheduled or its account is unavailable"
    );
    if !source_draft.is_empty() {
        tx.execute(
            "INSERT OR IGNORE INTO scheduled_draft_cleanup(account, draft_id) VALUES(?1, ?2)",
            params![account, source_draft],
        )?;
    }
    Ok(tx.commit()?)
}

/// Discard source drafts once their snapshots are durable. Calls on the same
/// engine share a lock so they do not race to remove the same draft.
pub async fn clean_drafts(engine: &Arc<Engine>, accounts: Option<&[String]>) -> Result<()> {
    // Soon again: a device was most likely offline.
    discard_drafts(engine, accounts, |_| 30).await
}

/// [`clean_drafts`] for a multi-user server, which tries further and further
/// apart, and in the end leaves in Drafts what could not be discarded (a
/// password refused, no Drafts folder): it would otherwise keep signing in to
/// the mailbox, and keep its credentials, for this alone.
pub async fn clean_drafts_on_server(engine: &Arc<Engine>) -> Result<()> {
    discard_drafts(engine, None, draft_retry_delay).await?;
    give_up_on_drafts(&engine.db.lock().unwrap())
}

async fn discard_drafts(
    engine: &Arc<Engine>,
    accounts: Option<&[String]>,
    delay: fn(u32) -> i64,
) -> Result<()> {
    let Ok(_worker) = engine.scheduled_draft_cleanup.try_lock() else {
        return Ok(());
    };
    let accounts = accounts.map(serde_json::to_string).transpose()?;
    loop {
        let row: Option<(String, String, u32)> = engine
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT account, draft_id, retry_count FROM scheduled_draft_cleanup WHERE retry_at <= ?1
             AND (?2 IS NULL OR account IN (SELECT value FROM json_each(?2)))
             ORDER BY retry_at, account, draft_id LIMIT 1",
                params![now(), accounts],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((account, draft_id, retry_count)) = row else {
            return Ok(());
        };
        let result = discard_draft(engine, &account, &draft_id, None).await;
        let db = engine.db.lock().unwrap();
        if result.is_ok() {
            db.execute(
                "DELETE FROM scheduled_draft_cleanup WHERE account = ?1 AND draft_id = ?2",
                params![account, draft_id],
            )?;
        } else {
            db.execute(
                "UPDATE scheduled_draft_cleanup SET retry_at = ?3, retry_count = retry_count + 1
                 WHERE account = ?1 AND draft_id = ?2",
                params![account, draft_id, now() + delay(retry_count)],
            )?;
        }
    }
}

/// Apart up to an hour: a draft left a while longer harms nobody, a password
/// refused over and over may lock its account.
fn draft_retry_delay(retry_count: u32) -> i64 {
    (30 * 2_i64.pow(retry_count.min(7))).min(60 * 60)
}

/// How often a multi-user server tries to discard a draft: for some three
/// days, longer than a mail server is down.
const MAX_DRAFT_TRIES: u32 = 80;

fn give_up_on_drafts(db: &Connection) -> Result<()> {
    db.execute(
        "DELETE FROM scheduled_draft_cleanup WHERE retry_count >= ?1",
        [MAX_DRAFT_TRIES],
    )?;
    Ok(())
}

fn finish(db: &Connection, id: &str, status: &str, detail: &str, retry_at: i64) -> Result<()> {
    db.execute(
        "UPDATE scheduled_mail SET status = ?2, detail = ?3, retry_at = ?4 WHERE id = ?1",
        params![id, status, detail, retry_at],
    )?;
    Ok(())
}

/// A reply to encrypted mail is encrypted unless "plain" was asked, but
/// delivery looks the parent up again: deleted or evicted by then, the reply
/// would go out in plaintext. Decide while queuing and keep the decision.
fn pin_reply_protection(db: &Connection, account: &str, payload: &mut Value) -> Result<()> {
    let (encrypt, _) = openpgp::store::reply_protection(
        db,
        account,
        payload["in_reply_to"].as_str().unwrap_or_default(),
        payload["encrypt"].as_bool().unwrap_or(false),
        payload["plain"].as_bool().unwrap_or(false),
    )?;
    if encrypt {
        payload["encrypt"] = json!(true);
    }
    Ok(())
}

pub async fn create(engine: &Engine, p: &Value) -> Result<()> {
    let time = future_time(p)?;
    let id = req_str(p, "id")?;
    let account = req_str(p, "account")?;
    let recipients = req_str(p, "to")?;
    let subject = req_str(p, "subject")?;
    anyhow::ensure!(
        !id.is_empty() && !account.is_empty() && !recipients.trim().is_empty(),
        "invalid scheduled message"
    );
    let mut payload = p.clone();
    payload["message_id"] = json!(allocate_message_id(&account, false));
    payload["draft_id"] = json!(allocate_message_id(&account, true));
    pin_reply_protection(&engine.db.lock().unwrap(), &account, &mut payload)?;
    payload["scheduled_peer_keys"] = recipient_keys(&openpgp::keyring::current(), p);
    let payload = tokio::task::spawn_blocking(move || -> Result<String> {
        let attachments = opt_attachments(&payload)?
            .into_iter()
            .map(smtp::AttachmentInput::snapshot)
            .collect::<Result<Vec<_>>>()?;
        payload["attachments"] = serde_json::to_value(attachments)?;
        Ok(serde_json::to_string(&payload)?)
    })
    .await??;
    insert_scheduled(
        &engine.db.lock().unwrap(),
        &id,
        time,
        &account,
        &recipients,
        &subject,
        &payload,
        p["source_draft_id"].as_str().unwrap_or_default(),
    )?;
    Ok(())
}

/// A message waiting to be sent, or one that needs the user.
#[derive(Debug, Clone, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScheduledItem {
    pub id: String,
    pub send_at: i64,
    /// `queued`, `sending`, `failed`, `uncertain`, `partial`, `cancelling`,
    /// `cancelled`, `orphaned`, or `unsaved` (sent, but its copy did not
    /// reach Sent).
    pub status: String,
    /// Why it failed, when it did.
    pub detail: String,
    /// When a queued message is tried again, 0 for not yet tried.
    pub retry_at: i64,
    pub subject: String,
    /// Its recipients, as one line.
    pub to: String,
    pub account: String,
}

/// Every scheduled message, soonest first.
#[derive(Debug, Default, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScheduledList {
    pub items: Vec<ScheduledItem>,
}

/// A scheduled message as the reader shows it.
#[derive(Debug, Default, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScheduledContent {
    pub from: String,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
    /// Iframe-ready, or null for a plain-text message.
    pub html: Option<String>,
    pub attachments: Vec<ScheduledFile>,
}

/// A file attached to a scheduled message, inline images left out.
#[derive(Debug, Default, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScheduledFile {
    pub filename: String,
    pub mime: String,
    /// Bytes.
    pub size: i64,
}

pub fn list(engine: &Engine) -> Result<Value> {
    let db = engine.db.lock().unwrap();
    let mut stmt = db.prepare(
        "SELECT id, send_at, status, detail, retry_at, subject, recipients, account
         FROM scheduled_mail WHERE status <> 'filing' ORDER BY send_at, id",
    )?;
    let items = stmt
        .query_map([], |row| {
            Ok(ScheduledItem {
                id: row.get(0)?,
                send_at: row.get(1)?,
                status: row.get(2)?,
                detail: row.get(3)?,
                retry_at: row.get(4)?,
                subject: row.get(5)?,
                to: row.get(6)?,
                account: row.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!(ScheduledList { items }))
}

pub fn reschedule(engine: &Engine, p: &Value, send_now: bool) -> Result<()> {
    let id = req_str(p, "id")?;
    let time = if send_now { now() } else { future_time(p)? };
    let changed = engine.db.lock().unwrap().execute(
        "UPDATE scheduled_mail SET send_at = ?2, retry_at = 0, retry_count = 0, status = 'queued', detail = ''
         WHERE id = ?1 AND (status IN ('queued', 'failed') OR (status = 'uncertain' AND ?3))
           AND EXISTS (SELECT 1 FROM accounts WHERE accounts.id = scheduled_mail.account)",
        params![id, time, p["confirm_uncertain"].as_bool().unwrap_or(false)],
    )?;
    anyhow::ensure!(
        changed == 1,
        "this scheduled message is no longer available for sending"
    );
    Ok(())
}

pub async fn cancel(engine: &Arc<Engine>, id: &str) -> Result<()> {
    let payload: Option<String> = engine
        .db
        .lock()
        .unwrap()
        .query_row(
            "UPDATE scheduled_mail SET status = 'cancelling'
         WHERE id = ?1 AND status IN ('queued', 'failed', 'uncertain', 'cancelled', 'orphaned')
           AND EXISTS (SELECT 1 FROM accounts WHERE accounts.id = scheduled_mail.account)
         RETURNING payload",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    let payload = payload.context("this scheduled message or its account is unavailable")?;
    let mut claim = ClaimGuard::new(&engine.db, id, "cancelling", "cancelled");
    let result = match serde_json::from_str::<Value>(&payload) {
        Ok(mut payload) => {
            // An invitation's calendar part is a file the composer can show.
            for attachment in payload["attachments"].as_array_mut().into_iter().flatten() {
                if let Some(attachment) = attachment.as_object_mut() {
                    attachment.remove("alternative");
                }
            }
            save_draft(engine, &payload).await
        }
        Err(err) => Err(err.into()),
    };
    {
        let db = engine.db.lock().unwrap();
        if let Err(err) = &result {
            // Stop sending even if the draft server is unreachable.
            db.execute(
                "UPDATE scheduled_mail SET status = 'cancelled', detail = ?2, retry_at = 0
                 WHERE id = ?1 AND status = 'cancelling'",
                params![id, format!("{err:#}")],
            )?;
        } else {
            db.execute("DELETE FROM scheduled_mail WHERE id = ?1", [id])?;
        }
    }
    claim.finish();
    result
}

pub fn read(engine: &Engine, id: &str) -> Result<Value> {
    let payload: String = engine.db.lock().unwrap().query_row(
        "SELECT payload FROM scheduled_mail WHERE id = ?1",
        [id],
        |row| row.get(0),
    )?;
    Ok(readable(&serde_json::from_str(&payload)?))
}

/// What the reader shows of a stored message: its addresses, its body both as
/// text and as iframe-ready HTML (inline images resolved from the snapshot,
/// remote content blocked as for any unknown sender), and its attachments.
fn readable(payload: &Value) -> Value {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let attachments = payload["attachments"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let html = payload["html"].as_str().unwrap_or_default();
    let html = (!html.trim().is_empty()).then(|| {
        let html = attachments.iter().fold(html.to_owned(), |html, att| {
            let cid = att["inline_id"].as_str().unwrap_or_default().trim();
            let data = att["data"].as_str().unwrap_or_default();
            if cid.is_empty() || data.is_empty() {
                return html;
            }
            let mime = att["mime"].as_str().unwrap_or("application/octet-stream");
            html.replace(&format!("cid:{cid}"), &format!("data:{mime};base64,{data}"))
        });
        crate::parse::prepare_message_html(
            &html,
            false,
            payload["subject"].as_str().unwrap_or_default(),
        )
    });
    let files = attachments
        .iter()
        .filter(|att| {
            att["inline_id"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .is_empty()
        })
        .map(|att| {
            let data = att["data"]
                .as_str()
                .unwrap_or_default()
                .trim_end_matches('=');
            ScheduledFile {
                filename: text(&att["filename"]),
                mime: text(&att["mime"]),
                size: i64::try_from(data.len() * 3 / 4).unwrap_or(i64::MAX),
            }
        })
        .collect();
    json!(ScheduledContent {
        from: text(&payload["from"]),
        to: text(&payload["to"]),
        cc: text(&payload["cc"]),
        bcc: text(&payload["bcc"]),
        subject: text(&payload["subject"]),
        body: text(&payload["body"]),
        html,
        attachments: files,
    })
}

/// How many messages wait in the queue, and the bytes they take in the store.
pub fn size(engine: &Engine) -> Result<(i64, i64)> {
    Ok(engine.db.lock().unwrap().query_row(
        "SELECT count(*), coalesce(sum(octet_length(payload)), 0) FROM scheduled_mail",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?)
}

pub fn dismiss(engine: &Engine, id: &str) -> Result<()> {
    let changed = engine.db.lock().unwrap().execute(
        "DELETE FROM scheduled_mail WHERE id = ?1
           AND status IN ('partial', 'cancelled', 'orphaned', 'uncertain', 'unsaved')",
        [id],
    )?;
    anyhow::ensure!(
        changed == 1,
        "this scheduled message is no longer available to dismiss"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_stored_message_with_inline_images_resolved() {
        let message = readable(&json!({
            "from": "me@example.com",
            "to": "you@example.com",
            "subject": "Hi",
            "body": "hello",
            "html": "<p>hello</p><img src=\"cid:pic@meron\">",
            "attachments": [
                { "filename": "pic.png", "mime": "image/png", "data": "iVBORw==", "inline_id": "pic@meron" },
                { "filename": "notes.txt", "mime": "text/plain", "data": "aGVsbG8=", "inline_id": "" },
            ],
        }));
        let html = message["html"].as_str().unwrap();
        assert!(html.contains("data:image/png;base64,iVBORw=="));
        assert!(!html.contains("cid:"));
        assert!(html.contains("Content-Security-Policy"));
        assert_eq!(
            message["attachments"],
            json!([{ "filename": "notes.txt", "mime": "text/plain", "size": 5 }])
        );
        assert_eq!(readable(&json!({ "body": "plain" }))["html"], Value::Null);
    }

    #[test]
    fn a_queued_reply_to_encrypted_mail_stays_encrypted_without_its_parent() {
        let db = crate::store::open_at(":memory:").unwrap();
        db.execute(
            "INSERT INTO messages (account, folder, msg_id, uid, subject, from_name, from_addr, date, body, json)
             VALUES ('a', 'INBOX', 1, 1, 's', 'n', 'x@example.com', 0, 'body', ?1)",
            [json!({ "message_id": "secret@example.com", "crypto": { "encrypted": true } }).to_string()],
        )
        .unwrap();
        let mut reply = json!({ "in_reply_to": "<secret@example.com>" });
        pin_reply_protection(&db, "a", &mut reply).unwrap();
        assert_eq!(reply["encrypt"], json!(true));

        let mut plain = json!({ "in_reply_to": "<secret@example.com>", "plain": true });
        pin_reply_protection(&db, "a", &mut plain).unwrap();
        assert_eq!(plain["encrypt"], Value::Null);

        let mut unrelated = json!({ "in_reply_to": "<other@example.com>" });
        pin_reply_protection(&db, "a", &mut unrelated).unwrap();
        assert_eq!(unrelated["encrypt"], Value::Null);
    }

    #[test]
    fn tells_refused_copies_from_unconfirmed_ones() {
        let refused = vec!["a@example.com".to_string()];
        let lost = vec!["b@example.com".to_string()];
        assert_eq!(partial_detail(&[], &[]), "");
        assert_eq!(
            partial_detail(&refused, &[]),
            "Not delivered to a@example.com"
        );
        let both = partial_detail(&refused, &lost);
        assert!(both.starts_with(
            "Not delivered to a@example.com\nDelivery to b@example.com could not be confirmed"
        ));
    }

    #[test]
    fn keeps_a_sent_message_whose_copy_missed_sent() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE accounts (id TEXT PRIMARY KEY, engine TEXT DEFAULT 'mail');
             INSERT INTO accounts(id) VALUES ('a');",
        )
        .unwrap();
        db.execute_batch(include_str!(
            "../store/db/migrations/0042_scheduled_mail.sql"
        ))
        .unwrap();
        db.execute_batch(
            "INSERT INTO scheduled_mail(id, send_at, status, detail, account, recipients, subject, payload) VALUES
            ('filed', 10, 'filing', '', 'a', 'you@example.com', '', '{}'),
            ('missed', 10, 'filing', '', 'a', 'you@example.com', '', '{}'),
            ('interrupted', 10, 'filing', '', 'a', 'you@example.com', '', '{}'),
            ('partial', 10, 'partial', 'them@example.com', 'a', 'you@example.com', '', '{}')",
        )
        .unwrap();
        record_filing(&db, "filed", Ok(())).unwrap();
        record_filing(&db, "missed", Err("no Sent folder found".into())).unwrap();
        record_filing(&db, "partial", Err("no Sent folder found".into())).unwrap();
        recover(&db).unwrap();
        let rows = db
            .prepare("SELECT id, status, detail FROM scheduled_mail ORDER BY id")
            .unwrap()
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            rows,
            [
                (
                    "interrupted".into(),
                    "unsaved".into(),
                    UNFILED_ON_EXIT.into()
                ),
                (
                    "missed".into(),
                    "unsaved".into(),
                    "no Sent folder found".into()
                ),
                (
                    "partial".into(),
                    "partial".into(),
                    "them@example.com\nNot saved to Sent: no Sent folder found".into()
                ),
            ]
        );
        // Removing the account leaves mail that already went out as it is.
        db.execute(
            "INSERT INTO scheduled_mail(id, send_at, status, account, recipients, subject, payload)
             VALUES ('filing', 10, 'filing', 'a', 'you@example.com', '', '{}'),
                    ('queued', 10, 'queued', 'a', 'you@example.com', '', '{}')",
            [],
        )
        .unwrap();
        db.execute("DELETE FROM accounts WHERE id = 'a'", [])
            .unwrap();
        let statuses = db
            .prepare("SELECT id, status FROM scheduled_mail ORDER BY id")
            .unwrap()
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            statuses,
            [
                ("filing".into(), "filing".into()),
                ("interrupted".into(), "unsaved".into()),
                ("missed".into(), "unsaved".into()),
                ("partial".into(), "partial".into()),
                ("queued".into(), "orphaned".into()),
            ]
        );
    }

    #[test]
    fn increases_and_caps_the_retry_delay() {
        assert_eq!(
            (0..8).map(retry_delay).collect::<Vec<_>>(),
            [30, 60, 120, 240, 480, 900, 900, 900]
        );
    }

    #[test]
    fn retries_certificate_errors_briefly_and_rejects_tls_protocol_errors() {
        let trust_error = || rustls::Error::InvalidCertificate(rustls::CertificateError::Expired);
        let smtp = crate::tls::UntrustedCertificate::from_io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            trust_error(),
        ));
        let oauth = anyhow::Error::new(ureq::Error::Rustls(trust_error()));
        let oauth_io = anyhow::Error::new(ureq::Error::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            trust_error(),
        )));
        for error in [smtp, oauth, oauth_io] {
            assert!(retryable(&error, 0));
            assert!(retryable(&error, 1));
            assert!(!retryable(&error, 2));
        }
        let protocol = anyhow::Error::new(ureq::Error::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "received plaintext instead of TLS",
        )));
        assert!(!retryable(&protocol, 0));
    }

    #[test]
    fn refuses_a_scheduled_send_after_a_recipient_key_changes() {
        use openpgp::{
            keyring::{Keyring, PeerKey, Source},
            keys,
        };
        let recipient = "peer@example.com";
        let make_ring = || {
            let key = keys::generate(&[recipient.into()]).unwrap().to_public_key();
            Keyring {
                peers: vec![PeerKey {
                    addr: recipient.into(),
                    fingerprint: keys::fingerprint_hex(&key.primary_key),
                    key,
                    source: Source::Autocrypt,
                    verified: false,
                    last_seen: 1,
                }],
                ..Default::default()
            }
        };
        let original = make_ring();
        let mut payload = json!({ "to": recipient });
        payload["scheduled_peer_keys"] = recipient_keys(&original, &payload);
        assert_ne!(payload["scheduled_peer_keys"], json!([]));
        assert!(check_recipient_keys(&original, &payload).is_ok());
        assert!(check_recipient_keys(&make_ring(), &payload).is_err());
    }

    #[test]
    fn claims_only_due_messages_and_does_not_resend_after_interruption() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE accounts (id TEXT PRIMARY KEY, engine TEXT DEFAULT 'mail');
             INSERT INTO accounts(id) VALUES ('a');",
        )
        .unwrap();
        db.execute_batch(include_str!(
            "../store/db/migrations/0042_scheduled_mail.sql"
        ))
        .unwrap();
        db.execute_batch(include_str!(
            "../store/db/migrations/0046_draft_cleanup_retries.sql"
        ))
        .unwrap();
        db.execute_batch(
            "INSERT INTO scheduled_mail(id, send_at, retry_at, account, recipients, subject, payload) VALUES
            ('due', 10, 0, 'a', 'you@example.com', '', '{}'),
            ('future', 20, 0, 'a', 'you@example.com', '', '{}'),
            ('retry', 5, 15, 'a', 'you@example.com', '', '{}')",
        )
        .unwrap();

        assert!(claim_due(&db, 10, Some("[]")).unwrap().is_none());
        assert_eq!(claim_due(&db, 10, None).unwrap().unwrap().0, "due");
        assert!(claim_due(&db, 10, None).unwrap().is_none());
        recover(&db).unwrap();
        assert!(claim_due(&db, 10, None).unwrap().is_none());
        assert_eq!(claim_due(&db, 15, None).unwrap().unwrap().0, "retry");
        let db = Mutex::new(db);
        drop(ClaimGuard::new(&db, "retry", "sending", "uncertain"));
        let db = db.into_inner().unwrap();
        assert_eq!(
            db.query_row(
                "SELECT status FROM scheduled_mail WHERE id = 'retry'",
                [],
                |row| { row.get::<_, String>(0) }
            )
            .unwrap(),
            "uncertain"
        );
        assert_eq!(claim_due(&db, 20, None).unwrap().unwrap().0, "future");
        insert_scheduled(
            &db,
            "queued-draft",
            30,
            "a",
            "you@example.com",
            "",
            "{}",
            "original@example.com",
        )
        .unwrap();
        assert_eq!(
            db.query_row("SELECT draft_id FROM scheduled_draft_cleanup", [], |row| {
                row.get::<_, String>(0)
            })
            .unwrap(),
            "original@example.com"
        );
        let drafts = || -> u32 {
            db.query_row("SELECT COUNT(*) FROM scheduled_draft_cleanup", [], |row| {
                row.get(0)
            })
            .unwrap()
        };
        for (tries, left) in [(MAX_DRAFT_TRIES - 1, 1), (MAX_DRAFT_TRIES, 0)] {
            db.execute(
                "UPDATE scheduled_draft_cleanup SET retry_count = ?1",
                [tries],
            )
            .unwrap();
            give_up_on_drafts(&db).unwrap();
            assert_eq!(drafts(), left);
        }
        db.execute("DELETE FROM accounts WHERE id = 'a'", [])
            .unwrap();
        assert!(claim_due(&db, 100, None).unwrap().is_none());
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM scheduled_mail", [], |row| row
                .get::<_, u32>(0))
                .unwrap(),
            4
        );
    }
}
