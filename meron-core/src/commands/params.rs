//! The params each typed command reads, as the frontends send them. The
//! manifest names each command's; `scripts/protocol/generate.ts` writes their
//! TypeScript, Kotlin and Go twins. A field the frontend may leave out has a
//! default, the one the command has always taken in its place.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Read `command`'s params. A key set to null counts as left out, as it
/// always has; so do params left out altogether, and a value of the wrong
/// type (a field that is not a list, say), as the commands read their JSON
/// before: a field it may leave out takes its default, one it can't do
/// without is missing.
pub(super) fn parse<T: Params>(command: &str, params: &Value) -> anyhow::Result<T> {
    let mut fields = match params {
        Value::Null => Default::default(),
        Value::Object(map) => map
            .iter()
            .filter(|(key, value)| !value.is_null() || T::NULLABLE.contains(&key.as_str()))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
        _ => anyhow::bail!("bad {command} params: not an object"),
    };
    loop {
        let params = Value::Object(fields);
        let err = match serde_path_to_error::deserialize(&params) {
            Ok(parsed) => return Ok(parsed),
            Err(err) => err,
        };
        let Value::Object(mut map) = params else {
            unreachable!()
        };
        // The field the error is in, if the request has it: dropped, it reads
        // as left out.
        let field = match err.path().iter().next() {
            Some(serde_path_to_error::Segment::Map { key })
                if map.contains_key(key) && !T::STRICT.contains(&key.as_str()) =>
            {
                key.clone()
            }
            // Named by its path, as `attachments[0]: …`.
            _ => anyhow::bail!("bad {command} params: {err}"),
        };
        map.remove(&field);
        fields = map;
    }
}

/// Lists of strings read item by item, as the commands read them before: a
/// list that is not one is empty.
mod strings {
    use serde::{Deserialize, Deserializer};
    use serde_json::Value;

    fn items<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Value>, D::Error> {
        Ok(match Value::deserialize(deserializer)? {
            Value::Array(items) => items,
            _ => Vec::new(),
        })
    }

    /// An item that is not a string is empty, keeping its place.
    pub fn or_empty<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
        Ok(items(deserializer)?
            .iter()
            .map(|item| item.as_str().unwrap_or_default().to_string())
            .collect())
    }

    /// A string, or empty for anything else.
    pub fn text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
        Ok(match Value::deserialize(deserializer)? {
            Value::String(text) => text,
            _ => String::new(),
        })
    }

    /// An item that is not a string is left out.
    pub fn only<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
        Ok(items(deserializer)?
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect())
    }
}

/// A command's params.
pub trait Params: DeserializeOwned {
    /// The fields a value of the wrong type is an error in rather than left
    /// out, where leaving it out would do something else: delete a tag, or
    /// skip a check.
    const STRICT: &'static [&'static str] = &[];
    /// The fields a null is a value in, not left out: `alerts` reset to the
    /// default.
    const NULLABLE: &'static [&'static str] = &[];
}

/// Params whose every field reads a mistyped value as left out.
macro_rules! lenient {
    ($($params:ty),* $(,)?) => { $(impl Params for $params {})* };
}

lenient!(
    NoParams,
    ChatListParams,
    ChatMessagesParams,
    ChatSearchParams,
    MailFolderListParams,
    MailThreadListParams,
    MailThreadReadParams,
    MailSyncParams,
    MailDiscardDraftParams,
    TasksItemsParams,
    TasksForThreadParams,
    TasksListCreateParams,
    TasksListRenameParams,
    TasksListParams,
    TasksListReorderParams,
    TasksCreateParams,
    TasksUpdateParams,
    TasksSetDoneParams,
    TasksDeleteParams,
    TasksReorderParams,
    AppPrefsGetParams,
    AppPrefsSetParams,
    ContactsNoteGetParams,
    ContactsNoteSetParams,
    MailSuggestContactsParams,
    MailContactThreadsParams,
    MailPeopleParams,
    MailMarkPeopleReadParams,
    MailMovePersonParams,
    MailPersonMessagesParams,
    SearchParseParams,
    SearchBuildParams,
    MailAllocateIdentityParams,
    MailParseRuleParams,
    MailRuleIdParams,
    MailSetTagsParams,
    MailSetMutedParams,
    CalendarEventsParams,
    CalendarGetParams,
    CalendarGuestSenderParams,
    InviteParams,
    InviteRespondParams,
    MailReactParams,
    AccountToggleParams,
    AccountSetColorParams,
    AccountSetNameParams,
    AccountSetSignatureParams,
    AccountSetChatWallpaperParams,
    AccountSetAliasesParams,
    AccountSetRssSyncIntervalParams,
    AccountSetRssRetentionParams,
    AccountReorderParams,
    MailMarkReadParams,
    MailMarkStarredParams,
    MailDeleteParams,
    MailMoveParams,
    MailArchiveParams,
    MailFolderCreateParams,
    MailFolderParams,
    MailFolderRenameParams,
    MailFolderSetNotifyParams,
    MailStarredItemsParams,
    ScheduledIdParams,
    ScheduledRescheduleParams,
    RssFeedParams,
    RssMoveFeedParams,
    RssRenameFeedParams,
    RssSetFeedFolderParams,
    AccountSetProxyParams,
    AccountSetCertPinParams,
    AccountProbeCertParams,
    AccountAutodiscoverParams,
    AvatarResolveParams,
    RestoreParams,
);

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

/// `tasks.items`: a list's tasks.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TasksItemsParams {
    pub list_id: String,
    #[serde(default)]
    pub include_completed: bool,
}

/// `tasks.forThread`: the tasks that point at a thread.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TasksForThreadParams {
    pub thread_id: String,
}

/// `tasks.listCreate`: a new local list.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TasksListCreateParams {
    #[serde(default)]
    pub title: String,
}

/// `tasks.listRename`.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TasksListRenameParams {
    pub list_id: String,
    pub title: String,
}

/// `tasks.listDelete` and `tasks.clearCompleted`: a command on one list.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TasksListParams {
    pub list_id: String,
}

/// `tasks.listReorder`: every list, in its new order.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TasksListReorderParams {
    pub list_ids: Vec<String>,
}

/// `tasks.create`: a new task, perhaps pointing at a message.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TasksCreateParams {
    #[serde(default)]
    pub list_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub notes: String,
    /// When it is due, in Unix seconds; 0 for no date.
    #[serde(default)]
    pub due_at: i64,
    /// Whether the due date has a time of day; none leaves it as the list
    /// keeps it.
    pub due_has_time: Option<bool>,
    /// The account, thread and message it points at, if any.
    #[serde(default)]
    pub account: String,
    #[serde(default)]
    pub thread_id: String,
    #[serde(default)]
    pub message_id: String,
}

/// `tasks.update`: a patch, so a field left out is left alone.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TasksUpdateParams {
    pub task_id: String,
    pub title: Option<String>,
    pub notes: Option<String>,
    /// When it is due, in Unix seconds; 0 for no date.
    pub due_at: Option<i64>,
    pub due_has_time: Option<bool>,
    /// Another list to move it to.
    pub list_id: Option<String>,
}

/// `tasks.setDone`.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TasksSetDoneParams {
    pub task_id: String,
    pub done: bool,
}

/// `tasks.delete`.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TasksDeleteParams {
    pub task_id: String,
}

/// `tasks.reorder`: a list's tasks, in their new order.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TasksReorderParams {
    pub list_id: String,
    pub task_ids: Vec<String>,
}

/// `app.prefsGet`: settings by key.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AppPrefsGetParams {
    #[serde(default, deserialize_with = "strings::only")]
    pub keys: Vec<String>,
    /// The frontend session reading, which claims write ordering from the
    /// one before it (a window reloaded). The core's read loop takes it,
    /// in the order requests arrive, before the command runs.
    #[serde(default)]
    pub session: String,
}

/// `app.prefsSet`: one setting.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AppPrefsSetParams {
    pub key: String,
    /// Any JSON; none clears the setting.
    #[serde(default)]
    pub value: Value,
    /// The write's place among the session's writes to the key, rising: an
    /// older one arriving late is dropped. None always applies.
    pub seq: Option<i64>,
    /// The frontend session the write comes from.
    #[serde(default)]
    pub session: String,
    /// Tell the desktop app's other windows the setting changed: the
    /// desktop bridge reads it, not the core.
    #[serde(default)]
    pub notify_windows: bool,
}

/// `contacts.noteGet`: contact notes, by their settings key.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ContactsNoteGetParams {
    /// Keys under `contact_note:`; any other is left out.
    #[serde(default, deserialize_with = "strings::only")]
    pub keys: Vec<String>,
}

/// `contacts.noteSet`: one contact note.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ContactsNoteSetParams {
    /// A key under `contact_note:`.
    pub key: String,
    /// The note; none clears it.
    #[serde(default)]
    pub value: Value,
}

/// `mail.suggestContacts`: correspondents, for autocomplete and the
/// Contacts panel.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailSuggestContactsParams {
    /// One account's correspondents; empty for every account's.
    #[serde(default)]
    pub account: String,
    #[serde(default)]
    pub query: String,
    /// How many; none is 8.
    pub limit: Option<u32>,
    /// The order: frequency when empty.
    #[serde(default)]
    pub sort: String,
    /// For the Contacts panel rather than autocomplete.
    #[serde(default)]
    pub directory: bool,
    /// Only addresses no address book holds.
    #[serde(default)]
    pub unsaved: bool,
    /// Which collected addresses autocomplete offers.
    #[serde(default)]
    pub from: String,
}

/// `mail.contactThreads`: a page of the threads with a correspondent.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailContactThreadsParams {
    pub addr: String,
    /// How many; none is 50, and at most 200.
    pub limit: Option<u32>,
    pub before_cursor: Option<String>,
}

/// `mail.people`: the people a smart folder grouped by person lists.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailPeopleParams {
    /// The smart folder, as `view:<id>`.
    pub account_id: String,
    /// Only people whose name or address holds this.
    #[serde(default)]
    pub query: String,
    /// How many; none is 200, and at most 2000.
    pub limit: Option<u32>,
    /// Only people with unread mail.
    #[serde(default)]
    pub unread_only: bool,
    /// With `unread_only`, the address of someone listed regardless, as their
    /// conversation is open; and its account, where those are kept apart.
    pub keep_addr: Option<String>,
    pub keep_account: Option<String>,
}

/// `mail.markPeopleRead`: mark read what a smart folder grouped by person
/// counts as unread.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailMarkPeopleReadParams {
    /// The smart folder, as `view:<id>`.
    pub account_id: String,
    /// Only mail from this address; none is everyone's.
    pub addr: Option<String>,
    /// With `addr`, the account it is in, where accounts are kept apart.
    pub only_account: Option<String>,
    /// Only the messages of these ids, and their copies; ones the user wrote too.
    pub message_ids: Option<Vec<String>>,
}

/// `mail.movePerson`: take someone out of a smart folder grouped by person, by
/// moving their mail out of its folders.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailMovePersonParams {
    /// The smart folder, as `view:<id>`.
    pub account_id: String,
    pub addr: String,
    /// The account the mail is in, where accounts are kept apart.
    pub only_account: Option<String>,
    /// Where to, by role: `archive`, `junk` or `trash`.
    pub target_role: String,
    /// The `placed_key` of the person as the user saw them: if it is other mail by
    /// now, none is moved.
    pub placed_key: String,
}

/// `mail.personMessages`: a page of the mail exchanged with one person.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailPersonMessagesParams {
    /// The smart folder, as `view:<id>`.
    pub account_id: String,
    pub addr: String,
    /// Only the mail in this account; none is in all of the smart folder's.
    pub only_account: Option<String>,
    /// How many; none is 20, and at most 200.
    pub limit: Option<u32>,
    pub before_cursor: Option<String>,
}

/// `search.parse`: a search's text, as the search form's fields.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SearchParseParams {
    #[serde(default)]
    pub query: String,
}

/// `search.build`: the search form's fields, as a search's text.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SearchBuildParams {
    /// None is a form left empty.
    pub fields: Option<crate::search_query::SearchFields>,
}

/// `mail.allocateIdentity`: a Message-ID for a message about to be written.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailAllocateIdentityParams {
    #[serde(default)]
    pub account_id: String,
    /// For a draft.
    #[serde(default)]
    pub draft: bool,
}

/// `mail.parseRule`: a shared rule, read back.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailParseRuleParams {
    pub source: String,
}

/// `mail.ruleSource`: a rule, as text to share.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailRuleSourceParams {
    pub rule: crate::store::Rule,
}

impl Params for MailRuleSourceParams {
    const STRICT: &'static [&'static str] = &["rule"];
}

/// `mail.setRules`: every rule, replacing them.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailSetRulesParams {
    pub rules: Vec<crate::store::Rule>,
    /// The rules as the editor last read them: saved only while they still
    /// are, else the answer says `conflict`.
    pub expected_rules: Option<Vec<crate::store::Rule>>,
}

impl Params for MailSetRulesParams {
    const STRICT: &'static [&'static str] = &["rules", "expected_rules"];
}

/// `mail.ruleMatches` and `mail.runRule`: a rule over the mail already here.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailRuleRunParams {
    pub id: String,
    /// The rule as the editor shows it: refused unless it still is.
    pub expected_rule: Option<crate::store::Rule>,
    /// `mail.runRule`: only this mail, as testing the rule answered it with
    /// its uids (what was shown for approval), rather than all it matches.
    pub only: Option<Vec<crate::store::RuleRunScope>>,
}

impl Params for MailRuleRunParams {
    const STRICT: &'static [&'static str] = &["expected_rule", "only"];
}

/// `mail.stopRule`: a command on one rule.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailRuleIdParams {
    pub id: String,
}

/// `mail.setTags`: tags on a thread.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailSetTagsParams {
    #[serde(default)]
    pub thread_id: String,
    /// The folder it is seen in, when not its own.
    #[serde(default)]
    pub folder: String,
    #[serde(default, deserialize_with = "strings::or_empty")]
    pub add: Vec<String>,
    #[serde(default, deserialize_with = "strings::or_empty")]
    pub remove: Vec<String>,
}

/// `mail.setMuted`: whether a conversation's new mail raises no notification.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailSetMutedParams {
    #[serde(default)]
    pub thread_id: String,
    pub muted: bool,
}

/// `mail.replaceTag`: rename a tag everywhere, or delete it.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailReplaceTagParams {
    #[serde(default)]
    pub tag: String,
    /// What it becomes; none deletes it.
    pub to: Option<String>,
    /// Saved searches, answered as they read after.
    #[serde(default, deserialize_with = "strings::or_empty")]
    pub queries: Vec<String>,
}

impl Params for MailReplaceTagParams {
    // Any `to` that is not a name is an error, never a delete.
    const STRICT: &'static [&'static str] = &["to"];
}

/// `calendar.events`: what the calendar shows over a span.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CalendarEventsParams {
    /// The span, in Unix seconds.
    #[serde(default)]
    pub from: i64,
    #[serde(default)]
    pub to: i64,
    /// Tasks with a due date too.
    #[serde(default)]
    pub include_tasks: bool,
    #[serde(default, deserialize_with = "strings::only")]
    pub hidden_calendars: Vec<String>,
    /// The client's IANA zone, which a browser's needn't be the host's.
    pub time_zone: Option<String>,
}

/// `calendar.get`: one event.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CalendarGetParams {
    pub event_id: String,
    /// The date of a series being read, whose people can be its own.
    pub occurrence: Option<i64>,
}

/// `calendar.guestSender`: who would invite the guests of an event.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CalendarGuestSenderParams {
    /// The event, empty for a new one.
    #[serde(default)]
    pub event_id: String,
    /// The calendar it is or goes in, empty for this device.
    #[serde(default)]
    pub calendar: String,
    /// The mail account to send from, empty for the usual one.
    #[serde(default)]
    pub send_from: String,
}

/// `calendar.delete`: an event, or one date of a series.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CalendarDeleteParams {
    pub event_id: String,
    /// One date of a series: only ever that date, never the series.
    pub recurrence_id: Option<i64>,
}

impl Params for CalendarDeleteParams {
    // Left out, the whole series would go.
    const STRICT: &'static [&'static str] = &["recurrence_id"];
}

/// `invite.addToCalendar` and `invite.removeFromCalendar`: an invitation in
/// mail.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct InviteParams {
    /// The message the invitation is in.
    pub message: String,
    /// Its thread.
    #[serde(default)]
    pub thread_id: String,
}

/// `invite.respond`: answer an invitation in mail.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct InviteRespondParams {
    pub message: String,
    #[serde(default)]
    pub thread_id: String,
    /// `accepted`, `tentative` or `declined`.
    pub response: String,
}

/// `mail.react`: react to a message with an emoji. It is mailed to everyone
/// on the message at once, and can't be taken back. A client that lets it be
/// undone first sends it with `prepare`, then again once it stands.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailReactParams {
    /// The message, one whose `can_react` is set.
    pub message: String,
    /// Exactly one emoji.
    pub emoji: String,
    /// Only check the reaction and note the message, so it can still be sent
    /// after the message was moved or deleted.
    #[serde(default)]
    pub prepare: bool,
}

/// `account.setImages`, `account.setConversationHtml`, `account.setUnified`,
/// `account.setMuted` and `account.setPaused`: one of an account's toggles.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountToggleParams {
    /// The account; `account_id` names it too.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub account_id: String,
    /// Anything but true turns it off.
    #[serde(default)]
    pub enabled: bool,
}

/// `account.setColor`: the colour of its rows in mixed lists.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountSetColorParams {
    /// The account; `account_id` names it too.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub account_id: String,
    /// `#rrggbb`, or empty for none.
    #[serde(default)]
    pub color: String,
}

/// `account.setName` and `account.setSenderName`: one of its names.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountSetNameParams {
    /// The account; `account_id` names it too.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub account_id: String,
    #[serde(default)]
    pub name: String,
}

/// `account.setSignature`: its own signature.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountSetSignatureParams {
    /// The account; `account_id` names it too.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub account_id: String,
    /// The signature; anything but an object follows the app-wide one,
    /// keeping any named signatures it has.
    #[serde(default)]
    pub signature: Value,
}

/// `account.setSaveSentCopy`: whether a sent message's copy goes to Sent.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountSetSaveSentCopyParams {
    /// The account; `account_id` names it too.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub account_id: String,
    /// None follows the provider's default.
    pub value: Option<bool>,
}

impl Params for AccountSetSaveSentCopyParams {
    // Anything else is an error, never the default.
    const STRICT: &'static [&'static str] = &["value"];
}

/// `account.setInviteCalendar`: the calendar its accepted invitations go in.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountSetInviteCalendarParams {
    /// The account; `account_id` names it too.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub account_id: String,
    /// A synced calendar's id, empty for this device, or none to follow the
    /// app-wide choice.
    pub value: Option<String>,
}

impl Params for AccountSetInviteCalendarParams {
    // Anything else is an error, never the app-wide choice.
    const STRICT: &'static [&'static str] = &["value"];
}

/// `account.setComposeDefaults`: the addresses its new mail starts with.
/// One left out or empty adds nothing.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountSetComposeDefaultsParams {
    /// The account; `account_id` names it too.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub account_id: String,
    /// One of the account's aliases; empty sends from its own address.
    #[serde(default)]
    pub from: String,
    /// An address list, as are the others.
    #[serde(default)]
    pub reply_to: String,
    #[serde(default)]
    pub cc: String,
    #[serde(default)]
    pub bcc: String,
}

impl Params for AccountSetComposeDefaultsParams {
    // Anything else is an error, never a cleared list.
    const STRICT: &'static [&'static str] = &["from", "reply_to", "cc", "bcc"];
}

/// `account.setChatWallpaper`: its chat wallpaper.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountSetChatWallpaperParams {
    /// The account; `account_id` names it too.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub account_id: String,
    /// `{ kind: "preset", presetId }`, `{ kind: "custom", url }` under
    /// `/media/wallpapers/`, or none.
    #[serde(default)]
    pub wallpaper: Value,
}

/// `account.setAliases`: its send-as aliases, the whole list.
#[derive(Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountSetAliasesParams {
    /// The account; `account_id` names it too.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub account_id: String,
    /// A list that can't be read is none.
    #[serde(default)]
    pub aliases: Vec<crate::store::Alias>,
}

/// `account.setRSSSyncInterval`: how often a feed account fetches.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountSetRssSyncIntervalParams {
    /// The account; `account_id` names it too.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub account_id: String,
    /// Minutes, kept between five and a day.
    pub minutes: Option<f64>,
}

/// `account.setRSSRetention`: how many articles its feeds keep.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountSetRssRetentionParams {
    /// The account; `account_id` names it too.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub account_id: String,
    /// 0 keeps all.
    pub limit: Option<f64>,
}

/// `account.reorder`: every account, in its new order.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountReorderParams {
    pub accounts: Vec<String>,
}

/// The messages or feed items a request names in a thread, as the commands
/// read them: left out (or only blank ids) names none, so the whole thread
/// is meant; anything else names some, even what is not a list of ids, so a
/// malformed selection acts on nothing rather than on the thread.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Selection {
    /// Whether it names any.
    pub names: bool,
    /// The ids it names that are strings.
    pub ids: Vec<String>,
}

impl Selection {
    pub fn of(value: &Value) -> Self {
        match value {
            Value::Null => Self::default(),
            Value::Array(items) => Self {
                names: items
                    .iter()
                    .any(|item| item.as_str().is_none_or(|id| !id.trim().is_empty())),
                ids: items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect(),
            },
            _ => Self {
                names: true,
                ids: Vec::new(),
            },
        }
    }
}

impl<'de> Deserialize<'de> for Selection {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::of(&Value::deserialize(deserializer)?))
    }
}

/// `mail.markRead`: mark a thread, some of its messages, or feed items read
/// or unread.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailMarkReadParams {
    #[serde(default)]
    pub thread_id: String,
    /// Read unless false.
    pub seen: Option<bool>,
    /// The folder the messages are in, when it is not the thread's.
    #[serde(default)]
    pub folder: String,
    /// Ids of its messages or feed items, to mark only those.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(with = "Vec<String>"))]
    pub message_ids: Selection,
    /// A feed's items by key, as mobile names them.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(with = "Vec<String>"))]
    pub item_keys: Selection,
}

/// `mail.markStarred`: star or unstar a thread, some of its messages, or
/// feed items.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailMarkStarredParams {
    #[serde(default)]
    pub thread_id: String,
    /// Starred unless false.
    pub starred: Option<bool>,
    /// The folder the messages are in, when it is not the thread's.
    #[serde(default)]
    pub folder: String,
    /// Ids of its messages or feed items, to mark only those.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(with = "Vec<String>"))]
    pub message_ids: Selection,
    /// A feed's items by key, as mobile names them.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(with = "Vec<String>"))]
    pub item_keys: Selection,
}

/// `mail.delete`: a thread, or some of its messages, to Trash.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailDeleteParams {
    #[serde(default)]
    pub thread_id: String,
    /// The folder it is viewed in, when it is not the thread's own.
    #[serde(default)]
    pub folder: String,
    /// Ids of its messages, to delete only those.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(with = "Vec<String>"))]
    pub message_ids: Selection,
}

/// `mail.move` and `mail.copy`: a thread, or some of its messages, to
/// another folder.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailMoveParams {
    #[serde(default)]
    pub thread_id: String,
    #[serde(default)]
    pub target_folder_id: String,
    /// The account the folder is in; `mail.move` takes empty for the
    /// thread's own, `mail.copy` needs one.
    #[serde(default)]
    pub target_account_id: String,
    /// Ids of its messages, to move or copy only those.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(with = "Vec<String>"))]
    pub message_ids: Selection,
}

/// `mail.archive`: a thread, archived as where it is viewed means.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailArchiveParams {
    #[serde(default)]
    pub thread_id: String,
}

/// `mail.folderCreate`: a folder of an account, or a feed account's folder
/// for its feeds.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailFolderCreateParams {
    #[serde(default)]
    pub account_id: String,
    #[serde(default)]
    pub name: String,
}

/// `mail.folderDelete`, `mail.emptyFolder` and `mail.markAllRead`: one
/// folder of an account.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailFolderParams {
    /// The account, or for `mail.markAllRead` the unified view or a view.
    #[serde(default)]
    pub account_id: String,
    /// `mail.markAllRead` takes the inbox for empty.
    #[serde(default)]
    pub folder_id: String,
}

/// `mail.folderRename`: a folder's new name.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailFolderRenameParams {
    #[serde(default)]
    pub account_id: String,
    #[serde(default)]
    pub folder_id: String,
    #[serde(default)]
    pub name: String,
}

/// `mail.folderSetNotify`: whether a folder's new mail raises a
/// notification.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailFolderSetNotifyParams {
    #[serde(default)]
    pub account_id: String,
    #[serde(default)]
    pub folder_id: String,
    /// Anything but true turns it off.
    #[serde(default)]
    pub enabled: bool,
}

/// `mail.starredItems`: a page of the Starred view.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailStarredItemsParams {
    #[serde(default)]
    pub query: String,
    /// `all` when left out.
    pub filter: Option<String>,
    /// Only threads with attachments.
    #[serde(default)]
    pub attachments: bool,
    /// 200 when left out.
    pub limit: Option<u32>,
    /// Where the last page ended.
    pub before_cursor: Option<String>,
}

/// A file the composer attached: its bytes as `data` (base64), or a `path`
/// the host put in place when it reads local files. A field that is not
/// text is empty.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MailAttachmentParams {
    #[serde(default, deserialize_with = "strings::text")]
    pub filename: String,
    #[serde(default, deserialize_with = "strings::text")]
    pub mime: String,
    /// Its `Content-ID`, when the HTML shows it inline.
    #[serde(default, deserialize_with = "strings::text")]
    pub inline_id: String,
    #[serde(default, deserialize_with = "strings::text")]
    pub data: String,
    #[serde(default, deserialize_with = "strings::text")]
    pub path: String,
    /// The host's name for a file it keeps; one it could no longer find
    /// comes with neither `data` nor `path`, and is refused.
    #[serde(default, deserialize_with = "strings::text")]
    pub key: String,
}

/// What the composer wrote, as a send or a draft reads it.
pub struct Composed<'a> {
    pub account_id: &'a str,
    /// The text fields the core reads by the same name.
    pub fields: Vec<(&'static str, &'a str)>,
    pub encrypt: bool,
    pub plain: bool,
    pub sign: Option<bool>,
    pub attachments: Option<&'a [MailAttachmentParams]>,
}

/// A message's params: the composer's fields and the one that names it. A
/// field of the wrong type is refused rather than read as unset: an
/// `encrypt` of "true" must not send in the clear.
macro_rules! message_params {
    (
        $(#[$doc:meta])* $name:ident,
        $(#[$id_doc:meta])* $id:ident
        $(, { $($extra:tt)* }, [$($strict:literal),*])?
    ) => {
        $(#[$doc])*
        #[derive(Debug, Default, Deserialize)]
        #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
        pub struct $name {
            #[serde(default)]
            pub account_id: String,
            #[serde(default)]
            pub to: String,
            #[serde(default)]
            pub cc: String,
            #[serde(default)]
            pub bcc: String,
            #[serde(default)]
            pub subject: String,
            #[serde(default)]
            pub body: String,
            #[serde(default)]
            pub html: String,
            #[serde(default)]
            pub in_reply_to: String,
            #[serde(default)]
            pub references: String,
            /// The `Message-ID` of the message it forwards, which is marked
            /// as forwarded once this is sent. Recipients don't see it.
            #[serde(default)]
            pub forwards: String,
            /// The account that message is in; any that holds it when left
            /// out.
            #[serde(default)]
            pub forwards_account: String,
            #[serde(default)]
            pub reply_to: String,
            /// The address it goes from, an alias's or the account's.
            #[serde(default)]
            pub from: String,
            $(#[$id_doc])*
            #[serde(default)]
            pub $id: String,
            /// End-to-end encrypt it (PGP/MIME): refused rather than sent in
            /// the clear when a recipient has no key.
            #[serde(default)]
            pub encrypt: bool,
            /// The user turned encryption off. Without it, a reply to
            /// encrypted mail, or a draft saved encrypted, stays encrypted
            /// whatever `encrypt` says. Not about the body's format.
            #[serde(default)]
            pub plain: bool,
            /// Sign it; left out follows the account's "Sign unencrypted
            /// mail".
            pub sign: Option<bool>,
            pub attachments: Option<Vec<MailAttachmentParams>>,
            $($($extra)*)?
        }

        impl Params for $name {
            const STRICT: &'static [&'static str] = &[
                "account_id",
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
                stringify!($id),
                "encrypt",
                "plain",
                "sign",
                "attachments",
                $($($strict,)*)?
            ];
        }

        impl $name {
            pub fn composed(&self) -> Composed<'_> {
                Composed {
                    account_id: &self.account_id,
                    fields: vec![
                        ("to", &self.to),
                        ("cc", &self.cc),
                        ("bcc", &self.bcc),
                        ("subject", &self.subject),
                        ("body", &self.body),
                        ("html", &self.html),
                        ("in_reply_to", &self.in_reply_to),
                        ("references", &self.references),
                        ("forwards", &self.forwards),
                        ("forwards_account", &self.forwards_account),
                        ("reply_to", &self.reply_to),
                        ("from", &self.from),
                        (stringify!($id), &self.$id),
                    ],
                    encrypt: self.encrypt,
                    plain: self.plain,
                    sign: self.sign,
                    attachments: self.attachments.as_deref(),
                }
            }
        }
    };
}

message_params!(
    /// `mail.send`: a message to send.
    MailSendParams,
    /// The `Message-ID` it goes out with, the composer's own.
    message_id
);

message_params!(
    /// `scheduled.create`: a message to keep in the outbox and send later.
    ScheduledCreateParams,
    /// The `Message-ID` it goes out with, the composer's own.
    message_id,
    {
        /// Its outbox id, the composer's own.
        #[serde(default)]
        pub id: String,
        /// When to send it, in Unix seconds: in the future.
        pub send_at: Option<i64>,
        /// The draft it replaces, which goes once it is kept.
        #[serde(default)]
        pub draft_id: String,
    },
    // Read as unset, a mistyped one would leave the draft behind.
    ["draft_id"]
);

message_params!(
    /// `mail.saveDraft`: a draft to keep, which need not have a recipient
    /// yet.
    MailSaveDraftParams,
    /// The draft, so a later save replaces it.
    draft_id,
    {
        /// Keep the files of the saved draft this replaces, before any in
        /// `attachments`: for a caller that doesn't hold them itself. Images
        /// shown in the replaced text go with it.
        #[serde(default)]
        pub keep_attachments: bool,
    },
    // Read as unset, a mistyped one would drop the files.
    ["keep_attachments"]
);

/// `scheduled.read`, `scheduled.cancel` and `scheduled.dismiss`: a message
/// in the outbox.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScheduledIdParams {
    pub id: String,
}

/// `scheduled.reschedule` and `scheduled.sendNow`: when to send a message
/// in the outbox.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScheduledRescheduleParams {
    pub id: String,
    /// In Unix seconds, in the future; `scheduled.sendNow` sends at once.
    pub send_at: Option<i64>,
    /// Send one whose earlier send may have gone out after all.
    #[serde(default)]
    pub confirm_uncertain: bool,
}

/// `rss.addFeed`: subscribe a feed account to a feed.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RssAddFeedParams {
    #[serde(default)]
    pub account_id: String,
    #[serde(default)]
    pub feed_url: String,
    /// The folder to file it in; left out keeps a re-added feed's own.
    pub folder: Option<String>,
    /// Its own settings; left out, a re-added feed keeps its own and a new
    /// one has the defaults.
    pub settings: Option<crate::rss::FeedSettings>,
}

impl Params for RssAddFeedParams {
    const STRICT: &'static [&'static str] = &["settings"];
}

/// `rss.removeFeed`: unsubscribe from a feed.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RssFeedParams {
    /// The feed's thread id.
    #[serde(default)]
    pub thread_id: String,
}

/// `rss.moveFeed`: a feed to another feed account.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RssMoveFeedParams {
    #[serde(default)]
    pub thread_id: String,
    /// The account; `target_account` names it too.
    #[serde(default)]
    pub target_account_id: String,
    #[serde(default)]
    pub target_account: String,
    /// Left out, the feed keeps its folder within the account, and has none
    /// in another.
    pub folder: Option<String>,
}

/// `rss.renameFeed`: a feed's title.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RssRenameFeedParams {
    #[serde(default)]
    pub thread_id: String,
    /// Empty restores the feed's own.
    #[serde(default)]
    pub title: String,
}

/// `rss.setFeedFolder`: the folder a feed is filed in.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RssSetFeedFolderParams {
    #[serde(default)]
    pub thread_id: String,
    /// Empty files it in none.
    #[serde(default)]
    pub folder: String,
}

/// `rss.feedSettings`: a feed's settings, read or written.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RssFeedSettingsParams {
    #[serde(default)]
    pub thread_id: String,
    /// Left out, they are only read.
    pub settings: Option<crate::rss::FeedSettings>,
}

impl Params for RssFeedSettingsParams {
    // Dropped, a write would be a read.
    const STRICT: &'static [&'static str] = &["settings"];
}

/// `account.setProxy`: how one account connects.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountSetProxyParams {
    /// The account; `account_id` names it too.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub account_id: String,
    /// Its own proxy, or a direct connection; anything else (or a custom
    /// one that names no server) follows the app-wide proxy.
    #[serde(default)]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "Option<crate::proxy::AccountProxy>")
    )]
    pub proxy: Value,
}

/// `account.setCertPin`: the certificates the user accepted for an
/// account's servers.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountSetCertPinParams {
    #[serde(default)]
    pub id: String,
    /// The IMAP server's; blank leaves it as it is.
    #[serde(default)]
    pub cert_pin: String,
    /// The submission server's; blank leaves it as it is.
    #[serde(default)]
    pub smtp_cert_pin: String,
}

/// `account.probeCert`: the certificate a server presents.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountProbeCertParams {
    #[serde(default)]
    pub host: String,
    /// The port to connect to. Nothing stands in for one left out: that
    /// is port 0, which fails.
    pub port: Option<u16>,
    /// `imap` or `smtp`, for `STARTTLS`.
    #[serde(default)]
    pub protocol: String,
    /// Upgrade a plain connection with `STARTTLS` rather than start in TLS.
    #[serde(default)]
    pub starttls: bool,
    /// The proxy to go through; left out, the app-wide one.
    #[serde(default)]
    #[cfg_attr(
        feature = "schema",
        schemars(with = "Option<crate::proxy::AccountProxy>")
    )]
    pub proxy: Value,
}

/// `account.setAliasSmtp`: an alias's own SMTP server.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountSetAliasSmtpParams {
    /// The account; `account_id` names it too.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub account_id: String,
    /// The alias's address.
    #[serde(default)]
    pub email: String,
    /// The server, signed in to first; none takes it away.
    pub smtp: Option<crate::store::AliasSmtp>,
    #[serde(default)]
    pub password: String,
}

impl Params for AccountSetAliasSmtpParams {
    // Dropped, the server would be taken away.
    const STRICT: &'static [&'static str] = &["smtp"];
}

/// `account.autodiscover`: the servers an address suggests.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountAutodiscoverParams {
    pub email: String,
}

/// `avatar.resolve`: a sender's picture.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AvatarResolveParams {
    #[serde(default)]
    pub email: String,
    /// In pixels, kept between 16 and 512; 96 when left out.
    pub size: Option<u32>,
}

/// `calendar.create`'s params are an [`EventInput`](crate::calendar::events::EventInput).
impl Params for crate::calendar::events::EventInput {
    const NULLABLE: &'static [&'static str] = &["alerts"];
}

/// `calendar.update`: change an event made here, or one of its occurrences.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CalendarUpdateParams {
    pub event_id: String,
    #[serde(flatten)]
    pub input: crate::calendar::events::EventInput,
}

impl Params for CalendarUpdateParams {
    const NULLABLE: &'static [&'static str] = &["alerts"];
}

/// `tasks.restore` and `calendar.restore`: undo a delete.
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RestoreParams {
    /// The `restore` the delete answered, as it was.
    #[serde(default)]
    pub restore: Value,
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
    fn reads_a_value_of_the_wrong_type_as_left_out() {
        let params: MailSyncParams =
            parse("mail.sync", &json!({ "account_id": "a", "folder": 3 })).unwrap();
        assert_eq!(
            (params.account_id.as_str(), params.folder.as_str()),
            ("a", "")
        );
        // A field inside one that is wrong drops the whole of it.
        let params: SearchBuildParams =
            parse("search.build", &json!({ "fields": { "from": 5 } })).unwrap();
        assert!(params.fields.is_none());
        // One the command can't do without is missing.
        let err =
            parse::<TasksSetDoneParams>("tasks.setDone", &json!({ "task_id": "t", "done": "yes" }))
                .unwrap_err();
        assert_eq!(
            err.to_string(),
            "bad tasks.setDone params: missing field `done`"
        );
    }

    #[test]
    fn a_strict_field_of_the_wrong_type_is_an_error() {
        let err = parse::<MailReplaceTagParams>("mail.replaceTag", &json!({ "tag": "a", "to": 5 }))
            .unwrap_err();
        assert!(
            err.to_string()
                .starts_with("bad mail.replaceTag params: to: invalid type"),
            "{err}"
        );
        let params: MailReplaceTagParams =
            parse("mail.replaceTag", &json!({ "tag": 5, "to": null })).unwrap();
        assert_eq!((params.tag.as_str(), params.to), ("", None));
    }

    #[test]
    fn reads_lists_of_strings_item_by_item() {
        let params: MailReplaceTagParams = parse(
            "mail.replaceTag",
            &json!({ "tag": "a", "queries": [7, "tag:a"] }),
        )
        .unwrap();
        assert_eq!(params.queries, ["", "tag:a"]);
        let params: AppPrefsGetParams =
            parse("app.prefsGet", &json!({ "keys": [7, "theme_id"] })).unwrap();
        assert_eq!(params.keys, ["theme_id"]);
        let params: AppPrefsGetParams =
            parse("app.prefsGet", &json!({ "keys": "theme_id" })).unwrap();
        assert!(params.keys.is_empty());
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        assert!(parse::<NoParams>("account.list", &json!([])).is_err());
        // Keys it doesn't read are left alone.
        assert!(parse::<NoParams>("account.list", &json!({ "extra": 1 })).is_ok());
    }

    /// An event's alerts: null resets them to the default, left out keeps
    /// them, and anything but a list resets them too, as the editor's
    /// requests were always read.
    #[test]
    fn a_null_alerts_is_a_value() {
        use crate::calendar::events::EventInput;
        let alerts = |params: Value| {
            let input: EventInput = parse("calendar.create", &params).unwrap();
            let update: CalendarUpdateParams = parse(
                "calendar.update",
                &json!({ "event_id": "e1" })
                    .as_object()
                    .unwrap()
                    .clone()
                    .into_iter()
                    .chain(params.as_object().unwrap().clone())
                    .collect(),
            )
            .unwrap();
            assert_eq!(update.input.alerts, input.alerts);
            input.alerts
        };
        assert_eq!(alerts(json!({})), None);
        assert_eq!(alerts(json!({ "alerts": null })), Some(None));
        assert_eq!(alerts(json!({ "alerts": "soon" })), Some(None));
        assert_eq!(
            alerts(json!({ "alerts": [10, "x", 5] })),
            Some(Some(vec![10, 5]))
        );
        // Every other field reads leniently, and a mistyped id is no series.
        let input: EventInput = parse(
            "calendar.create",
            &json!({ "title": 7, "start": "noon", "recurrence_id": "x", "original": [1] }),
        )
        .unwrap();
        assert_eq!(
            (
                input.title.as_str(),
                input.start,
                input.recurrence_id,
                input.original
            ),
            ("", 0, Some(i64::MIN), None)
        );
    }
}

/// `chat.signIn`: the next step in adding a chat account. Not printable: `value`
/// may be a password.
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatSignInParams {
    /// `start`, `qr`, `poll`, `resend`, `cancel`, or the kind of step `value`
    /// answers.
    pub input: String,
    /// What to sign in to, to start.
    #[serde(default)]
    pub service: String,
    /// Which attempt, after that.
    #[serde(default)]
    pub attempt: String,
    #[serde(default)]
    pub value: String,
}

impl Params for ChatSignInParams {
    const STRICT: &'static [&'static str] = &["value"];
}

/// `chat.signOut`: end a chat account's session and forget its messages.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatSignOutParams {
    pub account_id: String,
    /// Forget them even if the service can't be told.
    #[serde(default)]
    pub anyway: bool,
}

impl Params for ChatSignOutParams {
    const STRICT: &'static [&'static str] = &["anyway"];
}

/// `chat.list`: the chats of one account, or of all.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatListParams {
    #[serde(default)]
    pub account_id: String,
    #[serde(default)]
    pub archived: bool,
}

/// `chat.messages`: a page of a chat, from what is stored.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatMessagesParams {
    pub account_id: String,
    pub chat_id: i64,
    /// The last page's `next`, or empty for the newest messages.
    #[serde(default)]
    pub before: String,
    /// Only a thread, as a message names it, or empty for everything.
    #[serde(default)]
    pub thread: String,
    #[serde(default = "chat_page")]
    pub limit: u32,
}

fn chat_page() -> u32 {
    50
}

/// `chat.fetch`: get messages that aren't stored from the service.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatFetchParams {
    pub account_id: String,
    pub chat_id: i64,
    /// The message they come right before, or 0 for the newest.
    #[serde(default)]
    pub before: i64,
    /// A thread to get instead, as a message names it.
    #[serde(default)]
    pub thread: String,
}

impl Params for ChatFetchParams {
    const STRICT: &'static [&'static str] = &["before", "thread"];
}

/// `chat.join`: join a chat by its address, or a link to it, or begin one with
/// somebody by theirs.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatJoinParams {
    pub account_id: String,
    pub address: String,
}

impl Params for ChatJoinParams {
    const STRICT: &'static [&'static str] = &[];
}

/// `chat.writeTo`: find the chat with somebody, or begin one. Fails for this
/// account itself.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatWriteToParams {
    pub account_id: String,
    /// As a member or a mention has it, or a Telegram `@name`.
    pub actor: String,
}

impl Params for ChatWriteToParams {
    const STRICT: &'static [&'static str] = &[];
}

/// `chat.answerInvitation`: join a chat this account was invited to, or don't.
/// Or take up the chat a stranger began, or delete it.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatAnswerParams {
    pub account_id: String,
    pub chat_id: i64,
    pub accept: bool,
    /// Whether to hear nothing from that stranger, or group, again.
    pub block: Option<bool>,
}

impl Params for ChatAnswerParams {
    const STRICT: &'static [&'static str] = &[];
}

/// `chat.set`: change where a chat is listed and whether it is announced, on
/// all of the account's devices. What is left out stays.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatSetParams {
    pub account_id: String,
    pub chat_id: i64,
    #[serde(default)]
    pub muted: Option<bool>,
    #[serde(default)]
    pub pinned: Option<bool>,
    #[serde(default)]
    pub archived: Option<bool>,
}

impl Params for ChatSetParams {
    const STRICT: &'static [&'static str] = &["muted", "pinned", "archived"];
}

/// `chat.setAccount`: change how Meron treats an account, on this computer only.
/// What is left out stays.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatSetAccountParams {
    pub account_id: String,
    /// Whether to leave out notifications.
    #[serde(default)]
    pub muted: Option<bool>,
    /// Whether to stay disconnected: nothing comes in and nothing goes out.
    #[serde(default)]
    pub paused: Option<bool>,
    /// The background of its chats. The preset `plain` is the one without any.
    #[serde(default)]
    pub wallpaper: Option<crate::store::ChatWallpaper>,
}

impl Params for ChatSetAccountParams {
    const STRICT: &'static [&'static str] = &["muted", "paused", "wallpaper"];
}

/// `chat.leave`: leave a chat, which goes from the list.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatLeaveParams {
    pub account_id: String,
    pub chat_id: i64,
}

impl Params for ChatLeaveParams {
    const STRICT: &'static [&'static str] = &[];
}

/// `chat.verify`: have this device trusted, a step at a time.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatVerifyParams {
    pub account_id: String,
    /// `start` to compare emoji with another device of the account, or answer
    /// the one that asks; `poll`, `same`, `different` or `cancel` after that, or `cancel` alone to turn it down; or
    /// `key` with the account's recovery key.
    pub input: String,
    #[serde(default)]
    pub value: String,
}

impl Params for ChatVerifyParams {
    const STRICT: &'static [&'static str] = &["value"];
}

/// `chat.search`: messages with these words, in the chats of one account, or
/// of all, or in a single chat.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatSearchParams {
    #[serde(default)]
    pub account_id: String,
    /// The only chat to look in, one of the account's, or 0.
    #[serde(default)]
    pub chat_id: i64,
    pub query: String,
}

/// `chat.send`: write in a chat.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatSendParams {
    pub account_id: String,
    pub chat_id: i64,
    pub text: String,
    /// The message it answers, or 0.
    #[serde(default)]
    pub reply_to: i64,
    /// The thread it goes to, as a message names it, or empty.
    #[serde(default)]
    pub thread: String,
    /// What to send with it, each file in a message of its own.
    #[serde(default)]
    pub files: Vec<ChatSendFile>,
    /// Whether marks in the text, as in `**bold**`, are formatting.
    #[serde(default)]
    pub markup: bool,
    /// Who the names in the text are.
    #[serde(default)]
    pub mentions: Vec<ChatMention>,
}

impl Params for ChatSendParams {
    const STRICT: &'static [&'static str] = &["reply_to", "thread", "files", "markup", "mentions"];
}

/// `chat.forward`: send a message on to another chat, of this account or of
/// another, once its attachments are here. Text and attachments go as new
/// messages where the service can't say whose they were.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatForwardParams {
    pub account_id: String,
    pub message_id: i64,
    pub to_account_id: String,
    pub to_chat_id: i64,
}

impl Params for ChatForwardParams {
    const STRICT: &'static [&'static str] = &[];
}

/// `chat.saveDraft`: keep what is being written, for `chat.messages` to bring
/// back. It takes the place of the one before, and `chat.send` removes it.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatSaveDraftParams {
    pub account_id: String,
    pub chat_id: i64,
    /// The thread it is for, as a message names it, or empty.
    #[serde(default)]
    pub thread: String,
    /// Without text or a message it answers, there is no draft.
    pub text: String,
    /// The message it answers, or 0.
    #[serde(default)]
    pub reply_to: i64,
    /// Who the names in the text are.
    #[serde(default)]
    pub mentions: Vec<ChatMention>,
}

impl Params for ChatSaveDraftParams {
    const STRICT: &'static [&'static str] = &["thread", "reply_to", "mentions"];
}

/// Somebody named in a text.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatMention {
    /// As it is in the text, wherever it is.
    pub text: String,
    /// As `chat.members` has it.
    pub id: String,
}

/// `chat.typing`: tell the others in a chat that the user is writing, every few
/// seconds, or has stopped. Never fails for that alone.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatTypingParams {
    pub account_id: String,
    pub chat_id: i64,
    pub typing: bool,
}

impl Params for ChatTypingParams {
    const STRICT: &'static [&'static str] = &[];
}

/// `chat.members`: whom to mention, for what was typed of a name. Or who is in
/// the chat.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatMembersParams {
    pub account_id: String,
    pub chat_id: i64,
    #[serde(default)]
    pub typed: String,
    /// Everybody whose name fits, this account as well, or as many as the
    /// service lists. Without it, the few likeliest to be mentioned.
    #[serde(default)]
    pub all: bool,
}

impl Params for ChatMembersParams {
    const STRICT: &'static [&'static str] = &["typed", "all"];
}

/// A file on this machine, which is copied.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatSendFile {
    pub path: String,
    pub name: String,
    pub mime: String,
    /// In pixels, for a picture, or 0 when unknown.
    #[serde(default)]
    pub width: i32,
    #[serde(default)]
    pub height: i32,
    /// Whether it is a sound recorded to be sent as a voice message.
    #[serde(default)]
    pub voice: bool,
    /// How long a sound is, or 0 when unknown.
    #[serde(default)]
    pub duration_ms: i64,
}

/// `chat.download`: fetch an attachment, unless it is here.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatDownloadParams {
    pub account_id: String,
    pub message_id: i64,
    /// Which of the message's attachments, from 0.
    pub index: usize,
    /// The attachment's id: an edit can put another in its place.
    pub id: String,
}

impl Params for ChatDownloadParams {}

/// `chat.edit`: change a message this account sent.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatEditParams {
    pub account_id: String,
    pub message_id: i64,
    pub text: String,
    /// Whether the text is what the message's `source` was made into, and not
    /// its words alone.
    #[serde(default)]
    pub markup: bool,
    /// Who the names put in are.
    #[serde(default)]
    pub mentions: Vec<ChatMention>,
}

impl Params for ChatEditParams {
    const STRICT: &'static [&'static str] = &["markup", "mentions"];
}

/// `chat.delete`: delete a message, here or for everyone in the chat.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatDeleteParams {
    pub account_id: String,
    pub message_id: i64,
    pub for_everyone: bool,
}

impl Params for ChatDeleteParams {
    const STRICT: &'static [&'static str] = &[];
}

/// `chat.react`: add or take back a reaction.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatReactParams {
    pub account_id: String,
    pub message_id: i64,
    /// The emoji.
    pub key: String,
    pub added: bool,
}

impl Params for ChatReactParams {
    const STRICT: &'static [&'static str] = &[];
}

/// `chat.markRead` (everything up to a message), `chat.resend` and
/// `chat.discard` (one that failed).
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatMessageParams {
    pub account_id: String,
    pub message_id: i64,
}

impl Params for ChatMessageParams {
    const STRICT: &'static [&'static str] = &[];
}
