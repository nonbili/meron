//! `mail.markRead` and `mail.markStarred` for mobile: its own checks, error
//! texts and answer shapes on top of the shared command layer's
//! [`mark_read_checked`](crate::commands::mark_read_checked) and
//! [`mark_starred_checked`](crate::commands::mark_starred_checked).
//!
//! Mobile requires `seen` or `starred`, reads message ids its own way (the
//! last `#` segment, trimmed, as a number), and refuses a write to an account
//! whose stored credentials need reconnecting before it connects. Feed ids
//! keep mobile's own feed handling.

use super::super::*;
use super::{
    ParsedThreadId, has_requested_mobile_message_ids, mobile_message_id_uid,
    parse_thread_id_with_request_folder,
};

pub(crate) fn mark_mobile_thread_read(data_dir: &str, params: &Value) -> Result<Value, String> {
    let thread_id = req_str(params, "thread_id")?;
    let seen = req_bool(params, "seen")?;
    if is_rss_thread_id(&thread_id) {
        return mark_mobile_rss_thread_read(data_dir, params);
    }
    let parsed = parse_thread_id_with_request_folder(&thread_id, params)
        .ok_or_else(|| "invalid thread_id".to_string())?;
    let engine = crate::ffi::engine_for(data_dir)?;
    // Whole-thread marks go by the thread (read: every unread message in
    // every folder it spans; unread: its newest message); named messages or a
    // single-message id by their uids.
    let request = core_request(&parsed, params, "seen", seen);
    let before_write = || reconnect_check(&engine, &parsed.account);
    local_check(&parsed, &before_write)?;
    let result = crate::ffi::engine_block_on(crate::commands::mark_read_checked(
        &engine,
        &request,
        &before_write,
    ))?;
    Ok(with_change_id(result, &thread_id))
}

pub(crate) fn mark_mobile_thread_starred(data_dir: &str, params: &Value) -> Result<Value, String> {
    let thread_id = req_str(params, "thread_id")?;
    let starred = req_bool(params, "starred")?;
    if is_rss_thread_id(&thread_id) {
        return mark_mobile_rss_thread_starred(data_dir, params);
    }
    let parsed = parse_thread_id_with_request_folder(&thread_id, params)
        .ok_or_else(|| "invalid thread_id".to_string())?;
    let engine = crate::ffi::engine_for(data_dir)?;
    let request = core_request(&parsed, params, "starred", starred);
    let before_write = || reconnect_check(&engine, &parsed.account);
    local_check(&parsed, &before_write)?;
    let result = crate::ffi::engine_block_on(crate::commands::mark_starred_checked(
        &engine,
        &request,
        &before_write,
    ))?;
    Ok(with_change_id(result, &thread_id))
}

/// The core's mark request for a mobile one: its account and folder, with
/// the uids mobile reads from `message_ids` (else a single-message id's),
/// else the thread's key, its subject branch included.
fn core_request(parsed: &ParsedThreadId, params: &Value, flag: &str, value: bool) -> Value {
    let mut request = json!({ "account": parsed.account, "folder": parsed.folder });
    request[flag] = Value::Bool(value);
    if has_requested_mobile_message_ids(params) {
        let uids: Vec<u32> = params["message_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter_map(mobile_message_id_uid)
            .collect();
        request["uids"] = json!(uids);
    } else if let Some(uid) = parsed.uid {
        request["uids"] = json!([uid]);
    } else {
        request["thread_key"] = json!(
            parsed
                .subject_filter
                .as_deref()
                .map(|subject| store::branch_compound_key(&parsed.thread_key, subject))
                .unwrap_or_else(|| parsed.thread_key.clone())
        );
    }
    request
}

/// Mobile's check before a server write: the account's stored credentials
/// must be usable. Read through the engine's own connection to the store,
/// which the core does not hold while it asks.
fn reconnect_check(engine: &crate::engine::Engine, account: &str) -> anyhow::Result<()> {
    let creds = load_mobile_account_creds(&engine.db.lock().unwrap(), account)
        .map_err(anyhow::Error::msg)?;
    if account_needs_reconnect(&creds) {
        anyhow::bail!("account needs reconnect: {account}");
    }
    Ok(())
}

/// Mobile has no local folders: a local id answers as an account it does
/// not know (or cannot sign in to) before the core finds none either.
fn local_check(
    parsed: &ParsedThreadId,
    before_write: &dyn Fn() -> anyhow::Result<()>,
) -> Result<(), String> {
    if parsed.account == store::LOCAL_ACCOUNT_ID {
        before_write().map_err(|err| format!("{err:#}"))?;
    }
    Ok(())
}

/// `result`'s change named by the thread id mobile asked about, as it
/// always was, rather than as the core spells it.
fn with_change_id(mut result: Value, thread_id: &str) -> Value {
    if result.get("change").is_some_and(Value::is_object) {
        result["change"]["thread_id"] = json!(thread_id);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(subject_filter: Option<&str>, uid: Option<u32>) -> ParsedThreadId {
        ParsedThreadId {
            account: "me@example.com".into(),
            folder: "INBOX".into(),
            thread_key: "root@host".into(),
            uid,
            subject_filter: subject_filter.map(str::to_string),
        }
    }

    /// A subject-branched card marks its branch alone: the core is asked by
    /// the branch's compound key, never the root the sibling branches share.
    #[test]
    fn a_branched_card_marks_by_its_compound_key() {
        let request = core_request(&parsed(Some("New topic"), None), &json!({}), "seen", true);
        assert_eq!(
            request,
            json!({
                "account": "me@example.com",
                "folder": "INBOX",
                "seen": true,
                "thread_key": store::branch_compound_key("root@host", "New topic"),
            })
        );
        assert_eq!(
            store::split_thread_key(request["thread_key"].as_str().unwrap()),
            ("root@host".to_string(), Some("New topic".to_string()))
        );
    }

    /// Named messages, or a single-message id, go by uid as mobile reads
    /// them: the last segment, trimmed, `+` and `0` included.
    #[test]
    fn named_messages_go_by_mobile_uids() {
        let ids = json!({ "message_ids": ["a#INBOX#t.x#+11", " 12 ", "a#INBOX#0", "bogus"] });
        let request = core_request(&parsed(None, None), &ids, "starred", false);
        assert_eq!(request["uids"], json!([11, 12, 0]));
        assert!(request.get("thread_key").is_none());
        let single = core_request(&parsed(None, Some(7)), &json!({}), "seen", false);
        assert_eq!(single["uids"], json!([7]));
    }
}
