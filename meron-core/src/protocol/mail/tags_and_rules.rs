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

/// Every tag in use, on every account: mobile reads no account filter.
pub(crate) fn list_mobile_tags(data_dir: &str) -> Result<Value, String> {
    let engine = crate::ffi::engine_for(data_dir)?;
    crate::commands::tag_list(&engine, &json!({})).map_err(|err| format!("{err:#}"))
}

/// Rename a tag everywhere, or delete it, then let the server catch up on its
/// own, as a tag change on one thread does.
pub(crate) fn replace_mobile_tag(data_dir: &str, params: &Value) -> Result<Value, String> {
    // The request is checked before the store is opened, as it always was.
    crate::tags::parse_tag_replacement(params)?;
    let engine = crate::ffi::engine_for(data_dir)?;
    // On the engine's runtime, where the shared command spawns its pushes.
    crate::ffi::engine_block_on(async { crate::commands::replace_tag(&engine, params) })
}

pub(crate) fn mobile_rules(data_dir: &str) -> Result<Value, String> {
    with_mobile_db(data_dir, |conn| {
        let rules = store::rules_for_editing(&conn).map_err(|err| err.to_string())?;
        Ok(json!(store::RuleList::new(rules)))
    })
}

pub(crate) fn set_mobile_rules(data_dir: &str, params: &Value) -> Result<Value, String> {
    let rules = serde_json::from_value(params.get("rules").cloned().unwrap_or_default())
        .map_err(|err| err.to_string())?;
    with_mobile_db(data_dir, |conn| {
        if let Some(expected) = params
            .get("expected_rules")
            .filter(|value| !value.is_null())
        {
            let expected = serde_json::from_value::<Vec<store::Rule>>(expected.clone())
                .map_err(|err| err.to_string())?;
            let (rules, saved) = store::set_rules_if_current(&conn, &expected, rules)
                .map_err(|err| err.to_string())?;
            return Ok(json!(store::RuleList {
                rules,
                conflict: Some(!saved)
            }));
        }
        let rules = store::set_rules(&conn, rules).map_err(|err| err.to_string())?;
        Ok(json!(store::RuleList::new(rules)))
    })
}

pub(crate) fn mobile_rule_matches(data_dir: &str, params: &Value) -> Result<Value, String> {
    let id = req_str(params, "id")?;
    with_mobile_db(data_dir, |conn| {
        let count =
            store::count_existing_rule_matches(&conn, &id).map_err(|err| err.to_string())?;
        let without_body =
            store::count_existing_rule_without_body(&conn, &id).map_err(|err| err.to_string())?;
        Ok(json!(store::RuleCount {
            count,
            without_body: Some(without_body)
        }))
    })
}

pub(crate) fn mobile_rule_status(data_dir: &str) -> Result<Value, String> {
    with_mobile_db(data_dir, |conn| {
        let status = store::rule_status(&conn).map_err(|err| err.to_string())?;
        Ok(json!(status))
    })
}

pub(crate) fn stop_mobile_rule(data_dir: &str, params: &Value) -> Result<Value, String> {
    let id = req_str(params, "id")?;
    with_mobile_db(data_dir, |conn| {
        store::stop_rule(&conn, &id).map_err(|err| err.to_string())?;
        Ok(json!({ "ok": true }))
    })
}

pub(crate) fn run_mobile_rule(data_dir: &str, params: &Value) -> Result<Value, String> {
    let id = req_str(params, "id")?;
    let engine = crate::ffi::engine_for(data_dir)?;
    let count = crate::ffi::engine_block_on(crate::engine::run_rule_on_existing(&engine, &id))?;
    Ok(json!(store::RuleCount {
        count,
        without_body: None
    }))
}
