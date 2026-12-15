use super::super::*;
use super::{parse_thread_id_with_request_folder, requested_mobile_uids};
use base64::Engine as _;

/// `mail.messageSource`: one message's original RFC822 source, fetched from
/// the server by the engine's shared [`raw_message`](crate::engine::raw_message)
/// (desktop saves it the same way). Answers with the "Show original" summary
/// (`crate::message_source::summarize`), or with `raw: true`, the whole
/// message as base64 `data` for saving as .eml.
pub(crate) fn read_mobile_message_source(data_dir: &str, params: &Value) -> Result<Value, String> {
    let thread_id = req_str(params, "thread_id")?;
    if is_rss_thread_id(&thread_id) {
        return Err("feed items have no original message".to_string());
    }
    let parsed = parse_thread_id_with_request_folder(&thread_id, params)
        .ok_or_else(|| "invalid thread_id".to_string())?;
    let engine = crate::ffi::engine_for(data_dir)?;
    let uid = with_mobile_db(data_dir, |conn| {
        let creds = load_mobile_account_creds(&conn, &parsed.account)?;
        if account_needs_reconnect(&creds) {
            return Err(format!("account needs reconnect: {}", parsed.account));
        }
        let uid = requested_mobile_uids(&conn, &parsed, params)?
            .into_iter()
            .next()
            .ok_or_else(|| "missing message uid".to_string())?;
        Ok(json!(uid))
    })?
    .as_u64()
    .ok_or_else(|| "missing message uid".to_string())? as u32;
    let raw = crate::ffi::engine_block_on(crate::engine::raw_message(
        &engine,
        &parsed.account,
        &parsed.folder,
        uid,
    ))?;
    if params.get("raw").and_then(Value::as_bool).unwrap_or(false) {
        return Ok(json!({
            "size": raw.len(),
            "data": base64::engine::general_purpose::STANDARD.encode(&raw),
        }));
    }
    Ok(crate::message_source::summarize(
        &raw,
        crate::message_source::SOURCE_VIEW_LIMIT,
    ))
}
