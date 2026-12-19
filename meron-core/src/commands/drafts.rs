//! `mail.saveDraft` and `mail.discardDraft`: keep what the composer wrote in
//! the account's Drafts folder, and take it out again once it is sent or
//! thrown away.

use serde_json::{Value, json};
use std::sync::Arc;

use super::marks::parse_uid;
use super::read::{Target, mail_target};
use super::send::message_request;
use super::{CommandHost, MailDiscardDraftParams};
use crate::engine::{Engine, discard_draft, save_draft};

/// The composer's fields a draft keeps by the same name. `draft_id` names
/// the draft, so a later save replaces it.
const FIELDS: &[&str] = &[
    "to",
    "cc",
    "bcc",
    "subject",
    "body",
    "html",
    "in_reply_to",
    "references",
    "reply_to",
    "from",
    "draft_id",
];

/// Save the draft, replacing its earlier save. A draft need not have a
/// recipient yet; its attachments are read as a send's are.
pub(super) async fn save(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    params: &Value,
) -> anyhow::Result<Value> {
    let request = message_request(params, FIELDS, host.reads_local_files())?;
    save_draft(engine, &request).await?;
    Ok(json!({ "ok": true }))
}

/// Remove the draft `draft_id` of `account_id`, looked for first in the
/// thread `thread_id` names when it is one of the account's.
pub(super) async fn discard(
    engine: &Arc<Engine>,
    params: MailDiscardDraftParams,
) -> anyhow::Result<Value> {
    let account = params.account_id.as_str();
    let draft_id = params.draft_id.as_str();
    if account.is_empty() || draft_id.trim().is_empty() {
        return Ok(json!({ "ok": true, "deleted": 0 }));
    }
    let thread_key = thread_key(account, &params.thread_id);
    let deleted = discard_draft(engine, account, draft_id, thread_key.as_deref()).await?;
    Ok(json!({ "ok": true, "deleted": deleted, "permanent": true }))
}

/// The key the core finds a thread's draft by: the thread's own, or
/// `uid:<n>` for a single message's; none for another account's thread or
/// an id that names no mail. A draft is mail, so an id under a folder named
/// `rss` is a mail thread's, as the bridge read it.
fn thread_key(account: &str, thread_id: &str) -> Option<String> {
    match mail_target(thread_id)? {
        Target::Thread {
            account: owner,
            key,
            ..
        } if owner == account => Some(key),
        Target::Message {
            account: owner,
            uid,
            ..
        } if owner == account
            && uid > 0
            && thread_id.rsplit('#').next().and_then(parse_uid).is_some() =>
        {
            Some(format!("uid:{uid}"))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_is_searched_by_its_key() {
        let thread = "grace@example.org#INBOX#t.PG0xMEBleGFtcGxlLmNvbT4jR3JlZW5ob3VzZSBwbGFucw";
        let account = "grace@example.org";
        assert_eq!(
            thread_key(account, thread).as_deref(),
            Some("<m10@example.com>#Greenhouse plans")
        );
        assert_eq!(
            thread_key(account, "grace@example.org#INBOX#12").as_deref(),
            Some("uid:12")
        );
        assert_eq!(
            thread_key(account, "grace@example.org#rss#t.YWJj").as_deref(),
            Some("abc")
        );
        for other in [
            "ada@example.com#INBOX#12",
            "grace@example.org#INBOX#+12",
            "grace@example.org#INBOX#0",
            "rss-news#rss#feed-garden",
            "grace@example.org#rss#feed-garden",
            "nonsense",
            "",
        ] {
            assert_eq!(thread_key(account, other), None, "{other}");
        }
    }
}
