//! Rules as the frontend edits and runs them: `mail.rules`,
//! `mail.parseRule`, `mail.ruleSource`, `mail.setRules`, `mail.ruleMatches`,
//! `mail.runRule`, `mail.ruleStatus` and `mail.stopRule`; and the same under
//! the core's own names (`rules.list`, `rules.parse`, …). The parameters are
//! the same under both.

use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::{
    CommandHost, MailParseRuleParams, MailRuleIdParams, MailRuleRunParams, MailRuleSourceParams,
    MailSetRulesParams, NoParams, parse,
};
use crate::engine::{Engine, run_rule_on_existing_if_current};
use crate::store;

/// Answer a rule command by its frontend name.
pub(super) async fn dispatch(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    command: &str,
    params: &Value,
) -> anyhow::Result<Value> {
    match command {
        "mail.rules" => {
            parse::<NoParams>(command, params)?;
            rule_list(engine)
        }
        "mail.parseRule" => parse_rule(params),
        "mail.ruleSource" => rule_source(params),
        "mail.setRules" => {
            let p: MailSetRulesParams = parse(command, params)?;
            if !host.reads_local_files() {
                refuse_local_folders(&p.rules)?;
            }
            save_rules(engine, p)
        }
        "mail.ruleMatches" => rule_matches(engine, params),
        "mail.runRule" => run_rule(engine, params).await,
        "mail.ruleStatus" => {
            parse::<NoParams>(command, params)?;
            rule_status(engine)
        }
        "mail.stopRule" => stop_rule(engine, params),
        other => anyhow::bail!("unknown command: {other}"),
    }
}

/// Refuses rules that copy or move mail into local folders, for a host that
/// has none (a server's worker): they could never finish.
fn refuse_local_folders(rules: &[store::Rule]) -> anyhow::Result<()> {
    if rules.iter().any(store::rule_uses_local_folders) {
        anyhow::bail!("Rules that put mail in local folders are not available here");
    }
    Ok(())
}

/// The rules, as the editor shows them.
pub fn rule_list(engine: &Arc<Engine>) -> anyhow::Result<Value> {
    let db = engine.db.lock().unwrap();
    Ok(json!(store::RuleList::new(store::rules_for_editing(&db)?)))
}

/// A shared rule (`source`) read back into the one rule it holds.
pub fn parse_rule(p: &Value) -> anyhow::Result<Value> {
    let p: MailParseRuleParams = parse("mail.parseRule", p)?;
    let rule = store::parse_rule_source(&p.source)?;
    Ok(json!(store::RuleList::new(vec![rule])))
}

/// `rule` as text to share.
pub fn rule_source(p: &Value) -> anyhow::Result<Value> {
    let p: MailRuleSourceParams = parse("mail.ruleSource", p)?;
    Ok(json!(store::RuleSource {
        source: store::rule_source(&p.rule)?
    }))
}

/// Replace the rules with `rules`; only while they are still
/// `expected_rules`, when given (else the answer says `conflict`). None may
/// read message bodies where only headers are kept.
pub fn set_rules(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    save_rules(engine, parse("mail.setRules", p)?)
}

fn save_rules(engine: &Arc<Engine>, p: MailSetRulesParams) -> anyhow::Result<Value> {
    let MailSetRulesParams {
        rules,
        expected_rules,
    } = p;
    // Where only headers are kept (a server's worker), a rule that reads
    // bodies would have syncs download and keep them all the same.
    if !engine.prefetch_bodies.load(Ordering::Relaxed) && rules.iter().any(store::rule_reads_body) {
        anyhow::bail!("Rules that read the message body are not available here");
    }
    let db = engine.db.lock().unwrap();
    if let Some(expected) = expected_rules {
        let (rules, saved) = store::set_rules_if_current(&db, &expected, rules)?;
        return Ok(json!(store::RuleList {
            rules,
            conflict: Some(!saved)
        }));
    }
    let rules = store::set_rules(&db, rules)?;
    Ok(json!(store::RuleList::new(rules)))
}

/// How much mail already here rule `id` matches, and how much of it waits
/// for its body; refused unless the rule is still `expected_rule`, when
/// given.
pub fn rule_matches(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    let p: MailRuleRunParams = parse("mail.ruleMatches", p)?;
    let db = engine.db.lock().unwrap();
    if let Some(rule) = p.expected_rule.as_ref() {
        store::require_current_rule(&db, &p.id, rule)?;
    }
    let count = store::count_existing_rule_matches(&db, &p.id)?;
    let without_body = store::count_existing_rule_without_body(&db, &p.id)?;
    Ok(json!(store::RuleCount {
        count,
        without_body: Some(without_body)
    }))
}

/// Run rule `id` on the mail already here (or `only` some of it), unless it
/// is no longer `expected_rule`, when given.
pub async fn run_rule(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    let p: MailRuleRunParams = parse("mail.runRule", p)?;
    let count =
        run_rule_on_existing_if_current(engine, &p.id, p.expected_rule.as_ref(), p.only.as_deref())
            .await?;
    Ok(json!(store::RuleCount {
        count,
        without_body: None
    }))
}

/// What rules are running and what they did lately.
pub fn rule_status(engine: &Arc<Engine>) -> anyhow::Result<Value> {
    Ok(json!(store::rule_status(&engine.db.lock().unwrap())?))
}

/// Stop rule `id`'s run.
pub fn stop_rule(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    let p: MailRuleIdParams = parse("mail.stopRule", p)?;
    store::stop_rule(&engine.db.lock().unwrap(), &p.id)?;
    Ok(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Host;
    impl crate::engine::EngineHost for Host {
        fn open_db(&self) -> anyhow::Result<rusqlite::Connection> {
            store::open_at(":memory:")
        }
        fn apply_secret(&self, _: &rusqlite::Connection, _: &str, _: &mut crate::imap::Creds) {}
        fn store_secret(
            &self,
            _: &rusqlite::Connection,
            _: &str,
            _: &crate::secrets::Secrets,
        ) -> anyhow::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn only_a_host_with_local_folders_takes_rules_for_them() {
        let copy = json!({ "rules": [{ "copy_folder": "Receipts", "copy_account": "local" }] });
        let moving = json!({ "rules": [{ "move_to": "folder", "folder": "Receipts",
            "folder_account": "local" }] });
        let elsewhere = json!({ "rules": [{ "move_to": "folder", "folder": "Receipts",
            "folder_account": "grace@example.org" }] });
        let rules = |request: &Value| -> Vec<store::Rule> {
            serde_json::from_value(request["rules"].clone()).unwrap()
        };
        for request in [&copy, &moving] {
            assert_eq!(
                refuse_local_folders(&rules(request))
                    .unwrap_err()
                    .to_string(),
                "Rules that put mail in local folders are not available here"
            );
        }
        refuse_local_folders(&rules(&elsewhere)).unwrap();
    }

    #[test]
    fn headers_only_refuses_rules_that_read_bodies() {
        let engine = Arc::new(Engine::new(Box::new(Host)).unwrap());
        let body = json!({ "rules": [{ "tags": ["report"],
            "conditions": [{ "field": "subject_or_body", "value": "Monthly report" }] }] });
        let subject = json!({ "rules": [{ "tags": ["report"],
            "conditions": [{ "field": "subject", "value": "Monthly report" }] }] });
        set_rules(&engine, &body).unwrap();
        engine.prefetch_bodies.store(false, Ordering::Relaxed);
        let err = set_rules(&engine, &body).unwrap_err();
        assert_eq!(
            err.to_string(),
            "Rules that read the message body are not available here"
        );
        assert_eq!(
            set_rules(&engine, &subject).unwrap()["rules"][0]["tags"],
            json!(["report"])
        );
    }
}
