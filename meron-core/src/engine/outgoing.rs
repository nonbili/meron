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
    let attachments = opt_attachments(p)?;
    let requested_from = req_str(p, "from").unwrap_or_default();
    // End-to-end encryption is decided in the composer; here it is
    // enforced: an encrypted send never goes out unencrypted, and a reply
    // to encrypted mail is encrypted unless the caller explicitly asked
    // for plain (MCP, or a composer path that lost the flag).
    let (encrypt, implicit) = reply_protection(engine, p, &account, &in_reply_to)?;
    let creds = engine.ensure_valid_creds(&account).await?;
    let (from_addr, sender_name) = resolve_send_from(engine, &account, &creds, &requested_from)?;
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
            &creds,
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
        .await?;
        // The keys it went to are now the ones the composer compares
        // against. The mail is out: a failure here only
        // means the next send asks again.
        let recipients: Vec<String> = [&to, &cc, &bcc]
            .iter()
            .flat_map(|field| openpgp::outgoing::split_recipients(field))
            .collect();
        let used = openpgp::outgoing::chosen_peer_keys(&ring, &recipients);
        if let Err(err) = openpgp::store::record_used(&engine.db.lock().unwrap(), &used) {
            eprintln!("openpgp: couldn't record the keys used: {err:#}");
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
            p.get("sign").and_then(Value::as_bool),
        )?;
        smtp::send(
            &creds,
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
        .await?
    };
    Ok(SentMessage {
        account,
        raw,
        undelivered,
        unconfirmed,
    })
}

pub async fn save_draft(engine: &Arc<Engine>, p: &Value) -> Result<()> {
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
    let attachments = opt_attachments(p)?;
    let requested_from = req_str(p, "from").unwrap_or_default();
    let creds = engine.ensure_valid_creds(&account).await?;
    let (from_addr, sender_name) = resolve_send_from(engine, &account, &creds, &requested_from)?;
    // Stable per-draft Message-ID: each autosave reuses it so the IMAP
    // layer can find and prune the prior copy instead of piling up dups.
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
        &attachments,
        &in_reply_to,
        &references,
        &reply_to,
        &draft_id,
    )?;
    // The composer's sign switch travels with the draft, so a draft
    // reopened later is sent the way it was set.
    let raw = openpgp::outgoing::with_draft_sign(&raw, p.get("sign").and_then(Value::as_bool));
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
        let own = ring
            .default_key(&account)
            .context("can't save this draft encrypted: this account has no encryption key")?;
        let autocrypt = openpgp::autocrypt::header_value(
            &openpgp::outgoing::bare_addr(&from_addr),
            &own.public,
        )?;
        openpgp::outgoing::wrap(&raw, &[&own.public], &own.secret, &autocrypt)?
    } else {
        raw
    };
    append_to_drafts(engine, &account, &raw, &draft_id).await?;
    Ok(())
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
