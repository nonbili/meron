//! `mail.send`: send a message through the account's SMTP server, then file
//! its copy in Sent in the background.

use serde_json::{Map, Value, json};
use std::sync::Arc;

use super::{CommandHost, Composed, MailAttachmentParams, MailSendParams};
use crate::engine::{Engine, send_message};

/// Send what the composer wrote. Attachments come as `data` (base64), or as
/// a `path` the host put in place when it reads local files; one named only
/// by `key`, which the host could not find, is refused rather than sent
/// empty.
pub(super) async fn send(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    params: MailSendParams,
) -> anyhow::Result<Value> {
    let request = core_request(params.composed(), host.reads_local_files())?;
    let sent = send_message(engine, &request).await?;
    let result = sent_result(&sent.undelivered, &sent.unconfirmed);
    host.sent(sent.account, sent.raw);
    Ok(result)
}

/// Encrypted mail goes out as one copy per Bcc: some can be refused, or lost
/// unconfirmed, after the rest went out. That is not a failure (a retry
/// would duplicate it), but the composer says who didn't get it, and who may
/// have it already.
fn sent_result(undelivered: &[String], unconfirmed: &[String]) -> Value {
    json!(SendResult {
        ok: true,
        queued: false,
        undelivered: undelivered.to_vec(),
        unconfirmed: unconfirmed.to_vec(),
    })
}

/// The `mail.send` answer: the message went out, though maybe not to everyone.
#[derive(Debug, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SendResult {
    pub ok: bool,
    /// Always false: `mail.send` sends now; `scheduled.create` queues.
    pub queued: bool,
    /// The Bcc recipients of encrypted mail whose copy the server refused.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub undelivered: Vec<String>,
    /// The Bcc recipients of encrypted mail whose copy the server may have
    /// taken without confirming: sending it again could deliver it twice.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unconfirmed: Vec<String>,
}

/// The core's send request for the frontend's.
pub(super) fn core_request(
    message: Composed<'_>,
    reads_local_files: bool,
) -> anyhow::Result<Value> {
    if message
        .fields
        .iter()
        .any(|&(field, to)| field == "to" && to.is_empty())
    {
        anyhow::bail!("invalid message");
    }
    message_request(message, reads_local_files)
}

/// What the composer wrote, as the core reads a message to send or keep:
/// `account` for `account_id`, the text fields by the same name, the
/// encryption choices and the attachments.
pub(super) fn message_request(
    message: Composed<'_>,
    reads_local_files: bool,
) -> anyhow::Result<Value> {
    let mut request = Map::new();
    request.insert("account".into(), json!(message.account_id));
    for (field, value) in message.fields {
        request.insert(field.into(), json!(value));
    }
    request.insert("encrypt".into(), json!(message.encrypt));
    request.insert("plain".into(), json!(message.plain));
    // Unset leaves it to the account's "Sign unencrypted mail".
    if let Some(sign) = message.sign {
        request.insert("sign".into(), json!(sign));
    }
    request.insert(
        "attachments".into(),
        attachments(message.attachments, reads_local_files)?,
    );
    Ok(Value::Object(request))
}

fn attachments(
    items: Option<&[MailAttachmentParams]>,
    reads_local_files: bool,
) -> anyhow::Result<Value> {
    let Some(items) = items else {
        return Ok(Value::Null);
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let filename = &item.filename;
        if !item.path.is_empty() && !reads_local_files {
            anyhow::bail!("attachment {filename:?} can't be read here");
        }
        if item.data.is_empty() && item.path.is_empty() && !item.key.is_empty() {
            anyhow::bail!("attachment {filename:?} is no longer available");
        }
        let mut attachment = json!({
            "filename": filename,
            "mime": item.mime,
            "inline_id": item.inline_id,
        });
        if item.path.is_empty() {
            attachment["data"] = json!(item.data);
        } else {
            attachment["path"] = json!(item.path);
        }
        out.push(attachment);
    }
    Ok(Value::Array(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The core's request for a `mail.send` of `params`.
    fn request(params: &Value, reads_local_files: bool) -> anyhow::Result<Value> {
        let params: MailSendParams = super::super::parse("mail.send", params)?;
        core_request(params.composed(), reads_local_files)
    }

    #[test]
    fn the_core_is_asked_under_its_own_names() {
        let params = json!({
            "account_id": "acc",
            "to": "bob@example.com",
            "cc": "copy@example.com",
            "bcc": "blind@example.com",
            "subject": "Hello",
            "body": "plain",
            "html": "<p>plain</p>",
            "in_reply_to": "<parent@example.com>",
            "references": "<root@example.com>",
            "forwards": "<original@example.com>",
            "forwards_account": "other",
            "reply_to": "reply@example.com",
            "from": "Alice <alice@example.com>",
            "message_id": "<message@example.com>",
            "encrypt": true,
            "sign": false,
            "draft_id": "draft-1",
            "attachments": [{ "filename": "note.txt", "mime": "text/plain", "data": "bm90ZQ==" }],
        });
        assert_eq!(
            request(&params, false).unwrap(),
            json!({
                "account": "acc",
                "to": "bob@example.com",
                "cc": "copy@example.com",
                "bcc": "blind@example.com",
                "subject": "Hello",
                "body": "plain",
                "html": "<p>plain</p>",
                "in_reply_to": "<parent@example.com>",
                "references": "<root@example.com>",
                "forwards": "<original@example.com>",
                "forwards_account": "other",
                "reply_to": "reply@example.com",
                "from": "Alice <alice@example.com>",
                "message_id": "<message@example.com>",
                "encrypt": true,
                "plain": false,
                "sign": false,
                "attachments": [{ "filename": "note.txt", "mime": "text/plain", "inline_id": "", "data": "bm90ZQ==" }],
            })
        );
        // No sign switch: the account's default.
        let request = request(&json!({ "to": "bob@example.com" }), false).unwrap();
        assert!(request.get("sign").is_none());
        assert_eq!(request["attachments"], Value::Null);
    }

    /// A file on this machine only when the host's own bridge named it.
    #[test]
    fn attachment_paths_are_read_only_for_the_host() {
        let params = json!({
            "to": "bob@example.com",
            "attachments": [{ "filename": "report.pdf", "mime": "application/pdf", "path": "/srv/report.pdf", "key": "outgoing/r.pdf" }],
        });
        assert_eq!(
            request(&params, true).unwrap()["attachments"],
            json!([{ "filename": "report.pdf", "mime": "application/pdf", "inline_id": "", "path": "/srv/report.pdf" }])
        );
        let err = request(&params, false).unwrap_err();
        assert_eq!(
            err.to_string(),
            r#"attachment "report.pdf" can't be read here"#
        );
    }

    /// A file named only by a key the host could not find is not sent
    /// empty; an empty file sent as data is.
    #[test]
    fn a_missing_file_is_refused() {
        let gone = json!({ "to": "b@example.com", "attachments": [{ "filename": "a.pdf", "key": "outgoing/a.pdf" }] });
        assert!(request(&gone, true).is_err());
        let empty = json!({ "to": "b@example.com", "attachments": [{ "filename": "empty.txt", "data": "" }] });
        assert_eq!(
            request(&empty, false).unwrap()["attachments"][0]["data"],
            ""
        );
        for attachments in [json!("a.pdf"), json!(["a.pdf"])] {
            let params = json!({ "to": "b@example.com", "attachments": attachments });
            assert!(request(&params, true).is_err());
        }
    }

    /// A malformed field is refused, never read as unset.
    #[test]
    fn mistyped_fields_are_refused() {
        for (field, value) in [
            ("encrypt", json!("true")),
            ("plain", json!(1)),
            ("sign", json!("no")),
            ("subject", json!(7)),
            ("bcc", json!(["kai@example.net"])),
            ("account_id", json!({})),
        ] {
            let mut params = json!({ "to": "bob@example.com" });
            params[field] = value;
            let err = request(&params, false).unwrap_err().to_string();
            assert!(err.contains(field), "{field}: {err}");
        }
        let params = json!({ "to": "bob@example.com", "sign": null, "subject": null });
        assert!(request(&params, false).is_ok());
    }

    #[test]
    fn only_bcc_copies_that_went_astray_are_reported() {
        assert_eq!(
            sent_result(&[], &[]),
            json!({ "ok": true, "queued": false })
        );
        assert_eq!(
            sent_result(&["blind@example.com".into()], &["maybe@example.com".into()]),
            json!({ "ok": true, "queued": false, "undelivered": ["blind@example.com"], "unconfirmed": ["maybe@example.com"] })
        );
    }
}
