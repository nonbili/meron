use super::super::*;
use super::{mobile_named_uids, mobile_thread_key, parse_thread_id_with_request_folder};

/// Save a tag change locally, then let the server catch up on its own: a tag
/// needs no connection, and a failed push is retried by the next sync. Mobile
/// checks the thread id and the tags first, names messages its own way, and
/// tags through the shared command layer's [`set_tags`](crate::commands::set_tags).
pub(crate) fn set_mobile_thread_tags(data_dir: &str, params: &Value) -> Result<Value, String> {
    let thread_id = req_str(params, "thread_id")?;
    let parsed = parse_thread_id_with_request_folder(&thread_id, params)
        .ok_or_else(|| "invalid thread_id".to_string())?;
    let add = crate::tags::parse_tag_list(params.get("add"))?;
    let remove = crate::tags::parse_tag_list(params.get("remove"))?;
    // Mobile's store holds no local mail: a local id names nothing to tag.
    if parsed.account == store::LOCAL_ACCOUNT_ID {
        return Ok(json!(store::TagsSet::new(Vec::new())));
    }
    let engine = crate::ffi::engine_for(data_dir)?;
    // Named messages narrow the thread; none read as uids, it is the thread.
    let mut request = json!({
        "account": parsed.account,
        "folder": parsed.folder,
        "thread_key": mobile_thread_key(&parsed),
        "add": add,
        "remove": remove,
    });
    if let Some(uids) = mobile_named_uids(&parsed, params) {
        request["uids"] = json!(uids);
    }
    crate::ffi::engine_block_on(crate::commands::set_tags(&engine, &request))
}

/// Mute a conversation, or let it notify again.
pub(crate) fn set_mobile_thread_muted(data_dir: &str, params: &Value) -> Result<Value, String> {
    let params = serde_json::from_value(params.clone()).map_err(|err| err.to_string())?;
    let engine = crate::ffi::engine_for(data_dir)?;
    let db = engine.db.lock().unwrap();
    crate::commands::set_muted(&db, &params).map_err(|err| format!("{err:#}"))
}

/// Every tag in use, on every account: mobile reads no account filter.
pub(crate) fn list_mobile_tags(data_dir: &str) -> Result<Value, String> {
    let engine = crate::ffi::engine_for(data_dir)?;
    crate::commands::tag_list(&engine, &json!({})).map_err(|err| format!("{err:#}"))
}

/// Rename a tag everywhere, or delete it, then let the server catch up on its
/// own, as a tag change on one thread does.
pub(crate) fn replace_mobile_tag(data_dir: &str, params: &Value) -> Result<Value, String> {
    // The request is checked before the store is opened, as it always was.
    crate::commands::check_replace_tag(params).map_err(|err| format!("{err:#}"))?;
    let engine = crate::ffi::engine_for(data_dir)?;
    // On the engine's runtime, where the shared command spawns its pushes.
    crate::ffi::engine_block_on(async { crate::commands::replace_tag(&engine, params) })
}

// The rule commands, through the shared command layer's rule functions.
// Mobile checks `id` itself, and asks for neither `expected_rule` (the
// version a match count or run must still be) nor `only` (a run's scope):
// its rules are run whole, as they stand.

fn core_error(err: anyhow::Error) -> String {
    format!("{err:#}")
}

pub(crate) fn mobile_rules(data_dir: &str) -> Result<Value, String> {
    let engine = crate::ffi::engine_for(data_dir)?;
    crate::commands::rule_list(&engine).map_err(core_error)
}

pub(crate) fn set_mobile_rules(data_dir: &str, params: &Value) -> Result<Value, String> {
    let engine = crate::ffi::engine_for(data_dir)?;
    crate::commands::set_rules(&engine, params).map_err(core_error)
}

pub(crate) fn mobile_rule_matches(data_dir: &str, params: &Value) -> Result<Value, String> {
    let id = req_str(params, "id")?;
    let engine = crate::ffi::engine_for(data_dir)?;
    crate::commands::rule_matches(&engine, &json!({ "id": id })).map_err(core_error)
}

pub(crate) fn mobile_rule_status(data_dir: &str) -> Result<Value, String> {
    let engine = crate::ffi::engine_for(data_dir)?;
    crate::commands::rule_status(&engine).map_err(core_error)
}

pub(crate) fn stop_mobile_rule(data_dir: &str, params: &Value) -> Result<Value, String> {
    let id = req_str(params, "id")?;
    let engine = crate::ffi::engine_for(data_dir)?;
    crate::commands::stop_rule(&engine, &json!({ "id": id })).map_err(core_error)
}

pub(crate) fn run_mobile_rule(data_dir: &str, params: &Value) -> Result<Value, String> {
    let id = req_str(params, "id")?;
    let engine = crate::ffi::engine_for(data_dir)?;
    crate::ffi::engine_block_on(crate::commands::run_rule(&engine, &json!({ "id": id })))
}
