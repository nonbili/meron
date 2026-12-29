use super::*;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};

mod compose;
mod folders;
mod source;
mod sync;
mod tags_and_rules;
mod thread_flags;
mod thread_moves;
mod threads;

pub(crate) use compose::{
    discard_mobile_draft, finish_mobile_sent, respond_mobile_invite, save_mobile_draft,
    send_mobile_message, send_mobile_reaction,
};
pub(crate) use folders::{
    create_mobile_folder, delete_mobile_folder, empty_mobile_folder, list_mobile_folders,
    mark_mobile_folder_all_read, rename_mobile_folder, set_mobile_folder_notify,
};
pub(crate) use source::read_mobile_message_source;
pub use sync::messages_still_unread;
pub(crate) use sync::mobile_messages_still_unread;
pub(crate) use sync::sync_mobile_mail;
pub(crate) use tags_and_rules::{
    list_mobile_tags, mobile_rule_matches, mobile_rule_status, mobile_rules, replace_mobile_tag,
    run_mobile_rule, set_mobile_rules, set_mobile_thread_muted, set_mobile_thread_tags,
    stop_mobile_rule,
};
pub(crate) use thread_flags::{mark_mobile_thread_read, mark_mobile_thread_starred};
pub(crate) use thread_moves::{
    archive_mobile_thread, copy_mobile_thread, delete_mobile_thread, move_mobile_thread,
};
pub(crate) use threads::{
    list_mobile_contact_threads, list_mobile_starred_items, list_mobile_threads,
    read_mobile_people, read_mobile_thread,
};

pub(crate) fn cached_thread_uids(
    conn: &rusqlite::Connection,
    parsed: &ParsedThreadId,
) -> Result<Vec<u32>, String> {
    // A uid-style id names exactly one message; answer it directly. Its
    // display thread_key is "uid:{N}", which the store lookup below would no
    // longer match once a resync fills in the row's real thread_key.
    if let Some(uid) = parsed.uid {
        return Ok(vec![uid]);
    }
    store::resolve_message_uids(
        conn,
        &parsed.account,
        &parsed.folder,
        &parsed.thread_key,
        parsed.subject_filter.as_deref(),
        None,
        &[],
    )
    .map_err(|err| err.to_string())
}

pub(crate) fn has_requested_mobile_message_ids(params: &Value) -> bool {
    params
        .get("message_ids")
        .and_then(Value::as_array)
        .is_some_and(|items| {
            items
                .iter()
                .any(|item| item.as_str().is_some_and(|value| !value.trim().is_empty()))
        })
}

pub(crate) fn requested_mobile_uids(
    conn: &rusqlite::Connection,
    parsed: &ParsedThreadId,
    params: &Value,
) -> Result<Vec<u32>, String> {
    let uids = params
        .get("message_ids")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .filter_map(mobile_message_id_uid)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if has_requested_mobile_message_ids(params) {
        return Ok(uids);
    }
    cached_thread_uids(conn, parsed)
}

/// The shared commands' host hooks, as mobile answers them: its folder
/// watches, and the event that has the open thread read again. The rest of
/// what a command host does is for hosts with a frontend to tell, which
/// mobile's dispatch answers instead.
pub(crate) struct MobileCommandHost<'a> {
    data_dir: &'a str,
    /// Messages a command sent, for the caller to file in Sent once the
    /// command is done, as mobile files every send's copy before answering.
    sent: std::sync::Mutex<Vec<(String, Vec<u8>)>>,
    /// The calendar commands that changed the calendar, for the caller to
    /// announce after the Sent copy is filed.
    calendar_changes: std::sync::Mutex<Vec<String>>,
}

impl<'a> MobileCommandHost<'a> {
    pub(crate) fn new(data_dir: &'a str) -> Self {
        Self {
            data_dir,
            sent: Default::default(),
            calendar_changes: Default::default(),
        }
    }

    /// File what the command sent in Sent, then tell the UI the calendar
    /// changed: after the command, outside the engine's runtime, which
    /// filing blocks on.
    pub(crate) fn finish(&self, engine: &std::sync::Arc<crate::engine::Engine>) {
        for (account, raw) in self.sent.lock().unwrap().drain(..) {
            let _ = finish_mobile_sent(engine, &account, &raw);
        }
        for method in self.calendar_changes.lock().unwrap().drain(..) {
            crate::ffi::emit_event("calendar.changed", json!({ "method": method }));
        }
    }
}

impl crate::commands::CommandHost for MobileCommandHost<'_> {
    /// Not asked for: mobile's next folder sync picks up what a rename made.
    fn refresh_folders(&self, _account: &str) {}
    fn refresh_messages(&self, _account: &str, _folder: &str, _limit: u32) {}
    fn refresh_feeds(&self, _account: &str) {}
    /// Not asked for: mobile reads the thread its sync brought in.
    fn fill_thread_gaps(&self, _account: &str, _thread_key: &str) {}
    /// `mail.tailSynced`, the body-only refresh signal: the mobile UI
    /// answers it by reading just the open thread again.
    fn thread_bodies_fetched(&self, account: &str) -> crate::thread_read::BodiesFetchedHook {
        let account = account.to_string();
        Box::new(move || {
            let _ = crate::ffi::emit_event("mail.tailSynced", json!({ "account": account }));
        })
    }
    fn sent(&self, account: String, raw: Vec<u8>) {
        self.sent.lock().unwrap().push((account, raw));
    }
    fn reads_local_files(&self) -> bool {
        false
    }
    fn outbox_changed(&self) {}
    fn tasks_changed(&self, _command: &str) {}
    fn sync_calendars(&self, _calendars: Option<Vec<String>>) {}
    /// Mobile pauses accounts through its own command; its watchers are
    /// Android's.
    fn account_resumed(&self, _account: &str) {}
    fn calendar_changed(&self, command: &str) {
        self.calendar_changes
            .lock()
            .unwrap()
            .push(command.to_string());
    }
    fn sync_google_tasks(&self) {}
    fn serves_many_frontends(&self) -> bool {
        false
    }
    fn folder_notify_changed(&self, account: &str, folder: &str, enabled: bool) {
        crate::ffi::sync_foreground_notify_watch(self.data_dir, account, folder, enabled);
    }
    fn folders_gone(&self, account: &str, folders: &[String]) {
        for folder in folders {
            // Nothing is left to watch; a watcher would only fail to SELECT
            // the mailbox and reconnect forever.
            crate::ffi::forget_deleted_folder_watch(account, folder);
        }
        // A folder gone (or renamed, its opt-in kept under the new name) may
        // have freed a live slot.
        if !folders.is_empty() {
            crate::ffi::start_live_notify_watches(self.data_dir, account);
        }
    }
}

/// Mobile's check before a server write: each account's stored credentials
/// must be usable. Read through the engine's own connection to the store,
/// which the shared commands do not hold while they ask.
pub(crate) fn mobile_write_check(
    engine: &crate::engine::Engine,
    accounts: &[&str],
) -> anyhow::Result<()> {
    for account in accounts {
        let creds = load_mobile_account_creds(&engine.db.lock().unwrap(), account)
            .map_err(anyhow::Error::msg)?;
        if account_needs_reconnect(&creds) {
            anyhow::bail!("account needs reconnect: {account}");
        }
    }
    Ok(())
}

/// Mobile has no local folders: when any of `accounts` is theirs, the
/// request answers as one naming an account mobile does not know (or cannot
/// sign in to), by its write check, before the shared commands find no
/// local folders either.
pub(crate) fn refuse_mobile_local(
    accounts: &[&str],
    write_check: &dyn Fn() -> anyhow::Result<()>,
) -> Result<(), String> {
    if accounts.contains(&store::LOCAL_ACCOUNT_ID) {
        write_check().map_err(|err| format!("{err:#}"))?;
    }
    Ok(())
}

/// `result`'s change named by the thread id mobile asked about, as it
/// always was, rather than as the shared commands spell it.
pub(crate) fn with_change_id(mut result: Value, thread_id: &str) -> Value {
    if result.get("change").is_some_and(Value::is_object) {
        result["change"]["thread_id"] = json!(thread_id);
    }
    result
}

/// The uids a request names as mobile reads them: its `message_ids` (any
/// non-blank one makes it a selection, even when none reads as a uid), else
/// a single-message id's uid; none when it means the whole thread.
pub(crate) fn mobile_named_uids(parsed: &ParsedThreadId, params: &Value) -> Option<Vec<u32>> {
    if has_requested_mobile_message_ids(params) {
        return Some(
            params["message_ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter_map(mobile_message_id_uid)
                .collect(),
        );
    }
    parsed.uid.map(|uid| vec![uid])
}

/// The thread key a request names, its subject branch included.
pub(crate) fn mobile_thread_key(parsed: &ParsedThreadId) -> String {
    parsed
        .subject_filter
        .as_deref()
        .map(|subject| store::branch_compound_key(&parsed.thread_key, subject))
        .unwrap_or_else(|| parsed.thread_key.clone())
}

pub(crate) fn mobile_message_id_uid(value: &str) -> Option<u32> {
    value
        .trim()
        .rsplit('#')
        .next()
        .and_then(|uid| uid.parse::<u32>().ok())
}

pub(crate) fn find_cached_archive_folder(
    conn: &rusqlite::Connection,
    account: &str,
) -> Result<String, String> {
    let folders = store::get_folders(conn, account).map_err(|err| err.to_string())?;
    crate::engine::cached_archive_folder_from_folders(folders, "")
        .ok_or_else(|| "Archive folder not found for this account".to_string())
}

pub(crate) fn canon_folder(folder: &str) -> String {
    crate::mail_model::canon_folder(folder)
}

pub(crate) fn format_thread_id(account_id: &str, folder: &str, thread_key: &str) -> String {
    crate::mail_model::format_thread_id(account_id, folder, thread_key)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedThreadId {
    pub(crate) account: String,
    pub(crate) folder: String,
    pub(crate) thread_key: String,
    pub(crate) uid: Option<u32>,
    pub(crate) subject_filter: Option<String>,
}

pub(crate) fn parse_thread_id(thread_id: &str) -> Option<ParsedThreadId> {
    let first = thread_id.find('#')?;
    let last = thread_id.rfind('#')?;
    if first == 0 || last <= first {
        return None;
    }
    let account = thread_id[..first].to_string();
    let folder = thread_id[first + 1..last].to_string();
    let key = &thread_id[last + 1..];
    if let Some(encoded) = key.strip_prefix("t.") {
        let decoded = URL_SAFE_NO_PAD.decode(encoded.as_bytes()).ok()?;
        let thread_key = String::from_utf8(decoded).ok()?;
        let (root_thread_key, subject_filter) = store::split_thread_key(&thread_key);
        return Some(ParsedThreadId {
            account,
            folder,
            thread_key: root_thread_key,
            uid: None,
            subject_filter,
        });
    }
    let uid = key.parse::<u32>().ok()?;
    Some(ParsedThreadId {
        account,
        folder,
        thread_key: format!("uid:{uid}"),
        uid: Some(uid),
        subject_filter: None,
    })
}

pub(crate) fn parse_thread_id_with_request_folder(
    thread_id: &str,
    params: &Value,
) -> Option<ParsedThreadId> {
    let mut parsed = parse_thread_id(thread_id)?;
    if let Some(folder) = params
        .get("folder")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        // Canonicalize like `format_thread_id` does: clients spell the folder
        // however their UI keys it (the desktop sends "inbox"), and the store /
        // IMAP SELECT paths downstream need the canonical name.
        parsed.folder = canon_folder(folder);
    }
    Some(parsed)
}
