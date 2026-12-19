//! The params each typed command reads, as the frontends send them. The
//! manifest names each command's; `scripts/protocol/generate.ts` writes their
//! TypeScript, Kotlin and Go twins. A field the frontend may leave out has a
//! default, the one the command has always taken in its place.

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// Read `command`'s params. A key set to null counts as left out, as it
/// always has; so do params left out altogether.
pub(super) fn parse<T: DeserializeOwned>(command: &str, params: &Value) -> anyhow::Result<T> {
    let params = match params {
        Value::Null => Value::Object(Default::default()),
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(_, value)| !value.is_null())
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        ),
        _ => anyhow::bail!("bad {command} params: not an object"),
    };
    serde_json::from_value(params).map_err(|err| anyhow::anyhow!("bad {command} params: {err}"))
}

/// The params of a command that reads none.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct NoParams {}

/// `mail.folderList`: an account's folders.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailFolderListParams {
    #[serde(default)]
    pub account_id: String,
    /// Also refresh the list from the server, in the background.
    #[serde(default)]
    pub refresh: bool,
}

/// `mail.threadList` and `mail.search`: a page of threads.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailThreadListParams {
    /// An account, `unified` for the unified view, or `view:<id>` for a
    /// smart folder.
    #[serde(default)]
    pub account_id: String,
    /// The folder; empty is the inbox.
    #[serde(default)]
    pub folder_id: String,
    /// The unified view's folder role; empty is the folder.
    #[serde(default)]
    pub folder_role: String,
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub scope: String,
    /// `unread`, `starred` or empty.
    #[serde(default)]
    pub filter: String,
    /// Only threads with attachments.
    #[serde(default)]
    pub attachments: bool,
    /// The page's cursor: empty for the first.
    #[serde(default)]
    pub before_cursor: String,
    /// Threads per page; none, or not above zero, is the default.
    pub limit: Option<i64>,
    /// Also sync the folder, in the background.
    #[serde(default)]
    pub refresh: bool,
}

/// `mail.threadRead`: a page of a thread.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailThreadReadParams {
    #[serde(default)]
    pub thread_id: String,
    /// Messages per page; none reads the whole thread.
    pub limit: Option<u32>,
    /// The page's cursor: empty for the first.
    #[serde(default)]
    pub before_cursor: String,
    #[serde(default)]
    pub for_print: bool,
}

/// `mail.sync`: bring a folder, or a feed account's feeds, up to date.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailSyncParams {
    #[serde(default)]
    pub account_id: String,
    /// The folder; empty is the inbox.
    #[serde(default)]
    pub folder: String,
}

/// `mail.discardDraft`: remove a draft.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailDiscardDraftParams {
    #[serde(default)]
    pub account_id: String,
    #[serde(default)]
    pub draft_id: String,
    /// The thread the draft is in, where it is looked for first.
    #[serde(default)]
    pub thread_id: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_null_reads_as_left_out() {
        let params: MailSyncParams =
            parse("mail.sync", &json!({ "account_id": "a", "folder": null })).unwrap();
        assert_eq!(
            (params.account_id.as_str(), params.folder.as_str()),
            ("a", "")
        );
        let params: MailSyncParams = parse("mail.sync", &Value::Null).unwrap();
        assert_eq!(params.account_id, "");
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        let err = parse::<MailSyncParams>("mail.sync", &json!({ "folder": 3 })).unwrap_err();
        assert!(
            err.to_string().starts_with("bad mail.sync params: "),
            "{err}"
        );
        assert!(parse::<NoParams>("account.list", &json!([])).is_err());
        // Keys it doesn't read are left alone.
        assert!(parse::<NoParams>("account.list", &json!({ "extra": 1 })).is_ok());
    }
}
