use super::super::*;

const DRAFT_SYNC_LIMIT: u32 = 20;

/// Wait out a Sent copy the provider has not exposed yet, off the send call, and
/// tell the UI once it is cached — the thread card's message count is a message
/// short until then. Its own thread for the same reason the sync tail uses one:
/// the send has to return now, and this can take seconds.
fn watch_for_sent_copy(
    engine: &std::sync::Arc<crate::engine::Engine>,
    account_id: &str,
    copy: crate::engine::SentCopy,
) {
    let engine = engine.clone();
    let account_id = account_id.to_string();
    std::thread::spawn(move || {
        let account = account_id.clone();
        let observed = crate::ffi::engine_block_on(async move {
            anyhow::Ok(crate::engine::await_sent_copy(&engine, &account, &copy).await)
        })
        .unwrap_or(false);
        if observed {
            crate::ffi::emit_event(
                "mail.sentCopyCached",
                crate::engine::sent_copy_cached_detail(&account_id),
            );
        }
    });
}

/// What mobile asked for, as the engine reads a message: the text fields
/// mobile read (anything but text as none), `encrypt` and `plain` as given
/// or off, and `sign` only when given. Attachments go to the engine as
/// mobile read them, not copied through here.
fn engine_message(params: &Value, account_id: &str, fields: &[(&str, String)]) -> Value {
    let mut request = json!({
        "account": account_id,
        "encrypt": params.get("encrypt").and_then(Value::as_bool).unwrap_or(false),
        "plain": params.get("plain").and_then(Value::as_bool).unwrap_or(false),
    });
    for (field, value) in fields {
        request[*field] = json!(value);
    }
    if let Some(sign) = params.get("sign").and_then(Value::as_bool) {
        request["sign"] = json!(sign);
    }
    request
}

/// Send through the engine's
/// [`send_message_checked`](crate::engine::send_message_checked), the send
/// under the shared `mail.send`: it reuses the warm session pool while
/// foreground and resolves the sender, transport and encryption as desktop
/// does. Mobile refuses an account whose fresh credentials need reconnecting,
/// files the Sent copy before it answers, and answers in its own shape.
pub(crate) fn send_mobile_message(data_dir: &str, params: &Value) -> Result<Value, String> {
    let account_id = req_account_id(params)?;
    let to = req_str(params, "to")?;
    let attachments = parse_mobile_attachments(params)?;
    let mut fields = vec![("to", to)];
    for field in [
        "cc",
        "bcc",
        "subject",
        "body",
        "html",
        "in_reply_to",
        "references",
        "forwards",
        "forwards_account",
        "reply_to",
        "message_id",
        "from",
    ] {
        fields.push((field, opt_str(params, field)));
    }
    let request = engine_message(params, &account_id, &fields);
    let engine = crate::ffi::engine_for(data_dir)?;
    let check_creds = |creds: &Creds| {
        if account_needs_reconnect(creds) {
            anyhow::bail!("account needs reconnect: {account_id}");
        }
        Ok(())
    };
    let sent = crate::ffi::engine_block_on(crate::engine::send_message_checked(
        &engine,
        &request,
        attachments,
        &check_creds,
    ))?;
    let _ = finish_mobile_sent(&engine, &account_id, &sent.raw);
    Ok(json!({
        "ok": true,
        "sent_bytes": sent.raw.len(),
        "undelivered": sent.undelivered,
        "unconfirmed": sent.unconfirmed,
    }))
}

/// File the Sent copy of a message that just went out, shared by every
/// mobile send path. Says whether the copy reached Sent.
pub(crate) fn finish_mobile_sent(
    engine: &std::sync::Arc<crate::engine::Engine>,
    account_id: &str,
    raw: &[u8],
) -> Result<(), String> {
    match crate::ffi::engine_block_on(crate::engine::append_to_sent(engine, account_id, raw)) {
        // Announced either way. The reload the send itself runs covers the
        // mailbox and the open thread, but not the Kanban board's columns, so a
        // copy already cached still leaves counts there a message short. One
        // the provider has not filed yet lands after that reload entirely, so
        // it is waited for first.
        Ok(copy) => {
            if copy.worth_awaiting() {
                watch_for_sent_copy(engine, account_id, copy);
            } else {
                crate::ffi::emit_event(
                    "mail.sentCopyCached",
                    crate::engine::sent_copy_cached_detail(account_id),
                );
            }
            Ok(())
        }
        Err(err) => {
            crate::mlog!(
                crate::log::Level::Warn,
                "mail.send",
                "APPEND to Sent failed for {account_id}: {err}"
            );
            Err(format!("{err:#}"))
        }
    }
}

/// Answer a calendar invitation from its card, through the shared
/// [`respond_invite`](crate::commands::respond_invite): mobile checks the
/// request itself, files the reply's Sent copy before it answers, then says
/// the calendar changed.
pub(crate) fn respond_mobile_invite(data_dir: &str, params: &Value) -> Result<Value, String> {
    let message = req_str(params, "message")?;
    let thread_id = opt_str(params, "thread_id");
    let response = req_str(params, "response")?;
    crate::calendar::Response::parse(&response)
        .ok_or_else(|| format!("unknown invitation response: {response}"))?;
    let engine = crate::ffi::engine_for(data_dir)?;
    let host = super::MobileCommandHost::new(data_dir);
    let request = json!({ "message": message, "thread_id": thread_id, "response": response });
    let answer =
        crate::ffi::engine_block_on(crate::commands::respond_invite(&engine, &host, &request))?;
    host.finish(&engine);
    Ok(answer)
}

/// React to a message with an emoji, through the shared
/// [`react`](crate::commands::react), filing its Sent copy before it answers.
pub(crate) fn send_mobile_reaction(data_dir: &str, params: &Value) -> Result<Value, String> {
    let request = json!({
        "message": req_str(params, "message")?,
        "emoji": req_str(params, "emoji")?,
        "prepare": params["prepare"].as_bool().unwrap_or(false),
    });
    let engine = crate::ffi::engine_for(data_dir)?;
    let host = super::MobileCommandHost::new(data_dir);
    let answer = crate::ffi::engine_block_on(crate::commands::react(&engine, &host, &request))?;
    host.finish(&engine);
    Ok(answer)
}

/// Save a draft: built, signed and encrypted by the engine's
/// [`draft_message`](crate::engine::draft_message), as desktop's are, then
/// written over its earlier copy in Drafts and the folder refreshed, mobile's
/// way. Mobile checks the stored credentials first, and answers with the id
/// and size of what it saved.
pub(crate) fn save_mobile_draft(data_dir: &str, params: &Value) -> Result<Value, String> {
    let account_id = req_account_id(params)?;
    let draft_id = req_str(params, "draft_id")?;
    let attachments = parse_mobile_attachments(params)?;
    let mut fields = vec![("draft_id", draft_id.clone())];
    for field in [
        "to",
        "cc",
        "bcc",
        "subject",
        "body",
        "html",
        "in_reply_to",
        "references",
        "forwards",
        "forwards_account",
        "reply_to",
        "from",
    ] {
        fields.push((field, opt_str(params, field)));
    }
    let request = engine_message(params, &account_id, &fields);

    let engine = crate::ffi::engine_for(data_dir)?;
    with_mobile_db(data_dir, |conn| {
        let creds = load_mobile_account_creds(&conn, &account_id)?;
        if account_needs_reconnect(&creds) {
            return Err(format!("account needs reconnect: {account_id}"));
        }
        let raw = crate::engine::draft_message(&engine, &request, &attachments, &creds)
            .map_err(|err| format!("{err:#}"))?;
        let saved_id = draft_id.clone();
        let local_draft_id = draft_id.clone();
        let saved_bytes = raw.len();
        let drafts_folder =
            crate::ffi::engine_block_on(engine.with_write_session(&account_id, move |session| {
                let raw = raw.clone();
                let saved_id = saved_id.clone();
                Box::pin(async move {
                    let drafts = imap::find_drafts_folder(session)
                        .await?
                        .ok_or_else(|| anyhow::anyhow!("no Drafts folder found"))?;
                    imap::replace_draft(session, &drafts, &raw, &saved_id).await?;
                    anyhow::Ok(drafts)
                })
            }))?;
        // Read-only refresh, on its own session: the draft is already written
        // and must not be retried, and a draft we cannot parse must not make the
        // save look like it failed — the caller would drop the id it was
        // written under, leaving a copy nothing ever discards.
        let saved = json!({ "ok": true, "draft_id": draft_id, "saved_bytes": saved_bytes });
        let refresh = crate::ffi::engine_block_on(async {
            anyhow::Ok(
                crate::engine::refresh_written_folder(
                    &engine,
                    &account_id,
                    &drafts_folder,
                    DRAFT_SYNC_LIMIT,
                )
                .await,
            )
        })?;
        let Some(refresh) = refresh else {
            return Ok(saved);
        };
        let batch = &refresh.batch;
        store::upsert_messages(&conn, &account_id, &drafts_folder, &batch.messages)
            .map_err(|err| err.to_string())?;
        let keep_uid = batch
            .messages
            .iter()
            .filter(|message| message.message_id.eq_ignore_ascii_case(&local_draft_id))
            .map(|message| message.uid)
            .max();
        if keep_uid.is_some() {
            store::delete_draft_copies(
                &conn,
                &account_id,
                &drafts_folder,
                &local_draft_id,
                keep_uid,
            )
            .map_err(|err| err.to_string())?;
        }
        store::set_folder_state(
            &conn,
            &account_id,
            &drafts_folder,
            batch.uidvalidity,
            batch.uid_next,
        )
        .map_err(|err| err.to_string())?;
        Ok(saved)
    })
}

/// Discard a draft through the engine's
/// [`discard_draft`](crate::engine::discard_draft), the discard under the
/// shared `mail.discardDraft`, once mobile has checked the stored
/// credentials. Mobile names no thread, so no quick replies go with it.
pub(crate) fn discard_mobile_draft(data_dir: &str, params: &Value) -> Result<Value, String> {
    let account_id = req_account_id(params)?;
    let draft_id = opt_str(params, "draft_id");
    if draft_id.trim().is_empty() {
        return Ok(json!({ "ok": true, "deleted": 0, "permanent": true }));
    }
    let engine = crate::ffi::engine_for(data_dir)?;
    with_mobile_db(data_dir, |conn| {
        let creds = load_mobile_account_creds(&conn, &account_id)?;
        if account_needs_reconnect(&creds) {
            return Err(format!("account needs reconnect: {account_id}"));
        }
        Ok(())
    })?;
    let deleted = crate::ffi::engine_block_on(crate::engine::discard_draft(
        &engine,
        &account_id,
        &draft_id,
        None,
    ))?;
    Ok(json!({ "ok": true, "deleted": deleted, "permanent": true }))
}
