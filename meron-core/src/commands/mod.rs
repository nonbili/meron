//! Frontend commands: the requests the React frontend sends (`account.list`,
//! `mail.folderList`, ...), answered in the shape it reads, on any host's
//! [`Engine`]. Hosts keep only what is theirs (windows, dialogs, keychain,
//! updates) and pass these through unchanged: the desktop bridge, and the
//! multi-user server's workers.
//!
//! Commands move here group by group from the desktop bridge's translation
//! onto sidecar methods; the desktop contract fixtures
//! (`desktop/testdata/commands/`) pin each one's shape.

mod account_settings;
mod accounts;
mod avatar;
mod calendar;
mod connection_settings;
mod contacts;
mod drafts;
mod feeds;
mod folder_ops;
mod folders;
mod labels;
mod marks;
mod organize;
mod outbox;
mod placement;
mod prefs;
mod read;
mod rules;
mod send;
mod sync;
mod tasks;
#[cfg(test)]
mod tests;
mod threads;

use serde_json::Value;
use std::sync::Arc;

use crate::engine::Engine;

pub use calendar::respond_invite;
pub use contacts::contact_threads;
pub use folder_ops::{
    create_folder, create_folder_listed, delete_folder, delete_server_folder, empty_folder,
    empty_server_folder, mark_all_read, mark_all_read_unified, mark_feeds_read,
    mark_server_folder_read, rename_folder, rename_server_folder, set_folder_notify, starred_items,
};
pub use folders::{Folder, Folders, read as read_folders};
pub use labels::{replace_tag, set_tags, tag_list};
pub use marks::{BeforeWrite, mark_read, mark_read_checked, mark_starred, mark_starred_checked};
pub use placement::{
    archive_messages, copy_messages, copy_messages_checked, delete_messages,
    delete_messages_checked, move_messages, move_messages_checked,
};
pub use prefs::activate_pref_session;
pub use read::{ThreadRequest, read_message, read_thread};
pub use rules::{
    parse_rule, rule_list, rule_matches, rule_source, rule_status, run_rule, set_rules, stop_rule,
};
pub use send::SendResult;
pub use sync::SyncResult;
pub use threads::{recent, unified_recent};

/// What a command needs from the host beyond the engine.
pub trait CommandHost: Send + Sync {
    /// Refresh an account's folder list from its server in the background,
    /// telling the frontend when it changes. Returns at once.
    fn refresh_folders(&self, account: &str);
    /// Sync the newest `limit` messages of an account's folder in the
    /// background. Returns at once.
    fn refresh_messages(&self, account: &str, folder: &str, limit: u32);
    /// Fetch a feed account's feeds in the background. Returns at once.
    fn refresh_feeds(&self, account: &str);
    /// Bring in the messages a thread refers to that the store is missing, in
    /// the background, telling the frontend if any arrive. Returns at once.
    fn fill_thread_gaps(&self, account: &str, thread_key: &str);
    /// What to call once bodies a thread read left downloading are stored, so
    /// the frontend reads the thread again.
    fn thread_bodies_fetched(&self, account: &str) -> crate::thread_read::BodiesFetchedHook;
    /// File a sent message's copy (`raw`) in the account's Sent folder in
    /// the background, telling the frontend once it is there.
    fn sent(&self, account: String, raw: Vec<u8>);
    /// Whether a request may name files on this machine (an attachment's
    /// `path`): only when the host's own bridge put them there, never when
    /// the request comes from a browser.
    fn reads_local_files(&self) -> bool;
    /// Tell the frontend the outbox changed, so it reads it again.
    fn outbox_changed(&self);
    /// Tell the frontend a task command (`command`) changed the boards, so
    /// it reads them again.
    fn tasks_changed(&self, command: &str);
    /// Sync CalDAV calendars with their servers in the background: those
    /// named, or every account's when none are. Returns at once.
    fn sync_calendars(&self, calendars: Option<Vec<String>>);
    /// Tell the frontend a calendar command (`command`) changed the
    /// calendar, so it reads it again.
    fn calendar_changed(&self, command: &str);
    /// Sync Google Tasks in the background. Returns at once.
    fn sync_google_tasks(&self);
    /// Whether several frontends share this core at once (a user's browser
    /// tabs on a multi-user server's worker), rather than one window that
    /// replaces itself on a reload.
    fn serves_many_frontends(&self) -> bool;
    /// Folder `folder` of `account` was opted in to (`enabled`) or out of
    /// live sync and notifications: start or stop its watch to match.
    fn folder_notify_changed(&self, account: &str, folder: &str, enabled: bool);
    /// `account`'s `folders` are gone (deleted, or renamed away): stop
    /// watching them.
    fn folders_gone(&self, account: &str, folders: &[String]);
    /// Automatic checking of mail account `account` resumed: start its
    /// watchers again, where the host runs any.
    fn account_resumed(&self, account: &str);
}

/// The commands answered here.
pub const COMMANDS: &[&str] = &[
    "account.list",
    "account.setImages",
    "account.setConversationHtml",
    "account.setUnified",
    "account.setMuted",
    "account.setColor",
    "account.setName",
    "account.setSenderName",
    "account.setSignature",
    "account.setSaveSentCopy",
    "account.setInviteCalendar",
    "account.setChatWallpaper",
    "account.setRSSSyncInterval",
    "account.setRSSRetention",
    "account.setAliases",
    "account.reorder",
    "account.setPaused",
    "account.setProxy",
    "account.setCertPin",
    "account.probeCert",
    "account.setAliasSmtp",
    "account.autodiscover",
    "mail.folderList",
    "mail.folderCreate",
    "mail.folderDelete",
    "mail.folderRename",
    "mail.folderSetNotify",
    "mail.emptyFolder",
    "mail.markAllRead",
    "mail.starredItems",
    "mail.threadList",
    "mail.search",
    "mail.threadRead",
    "mail.markRead",
    "mail.markStarred",
    "mail.sync",
    "mail.send",
    "mail.saveDraft",
    "mail.discardDraft",
    "avatar.resolve",
    "mail.rules",
    "mail.parseRule",
    "mail.ruleSource",
    "mail.setRules",
    "mail.ruleMatches",
    "mail.runRule",
    "mail.ruleStatus",
    "mail.stopRule",
    "mail.setTags",
    "mail.tagList",
    "mail.replaceTag",
    "mail.delete",
    "mail.move",
    "mail.copy",
    "mail.archive",
    "scheduled.create",
    "scheduled.list",
    "scheduled.read",
    "scheduled.reschedule",
    "scheduled.sendNow",
    "scheduled.cancel",
    "scheduled.dismiss",
    "tasks.lists",
    "tasks.items",
    "tasks.forThread",
    "tasks.listCreate",
    "tasks.listRename",
    "tasks.listDelete",
    "tasks.listReorder",
    "tasks.create",
    "tasks.update",
    "tasks.setDone",
    "tasks.delete",
    "tasks.reorder",
    "tasks.clearCompleted",
    "tasks.restore",
    "app.prefsGet",
    "app.prefsSet",
    "mail.suggestContacts",
    "mail.contactThreads",
    "contacts.noteGet",
    "contacts.noteSet",
    "calendar.events",
    "calendar.get",
    "calendar.create",
    "calendar.update",
    "calendar.delete",
    "calendar.restore",
    "invite.addToCalendar",
    "invite.removeFromCalendar",
    "invite.respond",
    "rss.addFeed",
    "rss.removeFeed",
    "rss.moveFeed",
    "rss.renameFeed",
    "rss.setFeedFolder",
    "rss.feedSettings",
    "search.parse",
    "search.build",
    "mail.allocateIdentity",
];

/// Whether `command` is answered here.
pub fn handles(command: &str) -> bool {
    COMMANDS.contains(&command)
}

/// Answer a frontend command; an error for one not answered here.
pub async fn dispatch(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    command: &str,
    params: &Value,
) -> anyhow::Result<Value> {
    match command {
        "account.list" => accounts::list(engine).await,
        "account.setProxy"
        | "account.setCertPin"
        | "account.probeCert"
        | "account.setAliasSmtp"
        | "account.autodiscover" => connection_settings::dispatch(engine, command, params).await,
        command if command.starts_with("account.") => {
            account_settings::dispatch(engine, host, command, params).await
        }
        "mail.folderList" => folders::list(engine, host, params).await,
        "mail.folderCreate"
        | "mail.folderDelete"
        | "mail.folderRename"
        | "mail.folderSetNotify"
        | "mail.emptyFolder"
        | "mail.markAllRead"
        | "mail.starredItems" => folder_ops::dispatch(engine, host, command, params).await,
        // A search is a thread list with a query.
        "mail.threadList" | "mail.search" => threads::list(engine, host, params).await,
        "mail.threadRead" => read::read(engine, host, params).await,
        "mail.markRead" => marks::mark(engine, marks::Flag::Seen, params).await,
        "mail.markStarred" => marks::mark(engine, marks::Flag::Starred, params).await,
        "mail.sync" => sync::sync(engine, host, params).await,
        "mail.send" => send::send(engine, host, params).await,
        "mail.saveDraft" => drafts::save(engine, host, params).await,
        "mail.discardDraft" => drafts::discard(engine, params).await,
        "avatar.resolve" => avatar::resolve(engine, params).await,
        "mail.rules" | "mail.parseRule" | "mail.ruleSource" | "mail.setRules"
        | "mail.ruleMatches" | "mail.runRule" | "mail.ruleStatus" | "mail.stopRule" => {
            rules::dispatch(engine, host, command, params).await
        }
        "mail.setTags" => labels::set(engine, params).await,
        "mail.tagList" => tag_list(engine, &serde_json::json!({})),
        "mail.replaceTag" => replace_tag(engine, params),
        "mail.delete" => organize::delete(engine, params).await,
        "mail.move" => organize::move_to(engine, params).await,
        "mail.copy" => organize::copy(engine, params).await,
        "mail.archive" => organize::archive(engine, params).await,
        command if command.starts_with("scheduled.") => {
            outbox::dispatch(engine, host, command, params).await
        }
        command if command.starts_with("tasks.") => {
            tasks::dispatch(engine, host, command, params).await
        }
        "app.prefsGet" | "app.prefsSet" => prefs::dispatch(engine, host, command, params).await,
        "mail.suggestContacts" => contacts::suggest(engine, params),
        "mail.contactThreads" => contacts::contact_threads(engine, params),
        "contacts.noteGet" | "contacts.noteSet" => {
            contacts::note(engine, host, command, params).await
        }
        "calendar.events"
        | "calendar.get"
        | "calendar.create"
        | "calendar.update"
        | "calendar.delete"
        | "calendar.restore"
        | "invite.addToCalendar"
        | "invite.removeFromCalendar"
        | "invite.respond" => calendar::dispatch(engine, host, command, params).await,
        "rss.addFeed" | "rss.removeFeed" | "rss.moveFeed" | "rss.renameFeed"
        | "rss.setFeedFolder" | "rss.feedSettings" => {
            feeds::dispatch(engine, command, params).await
        }
        // Between a search's text and the search form's fields.
        "search.parse" | "search.build" => crate::search_query::handle_request(command, params)
            .ok_or_else(|| anyhow::anyhow!("bad {command} request")),
        // A Message-ID for a message about to be written, on the account's
        // domain, so a reply can name it before it is sent.
        "mail.allocateIdentity" => Ok(serde_json::json!({
            "message_id": crate::mail_model::allocate_message_id(
                str_param(params, "account_id"),
                bool_param(params, "draft"),
            )
        })),
        other => Err(anyhow::anyhow!("unknown command: {other}")),
    }
}

/// A string parameter, empty when absent or not a string.
fn str_param<'a>(params: &'a Value, key: &str) -> &'a str {
    params.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// A boolean parameter, false when absent or not a boolean.
fn bool_param(params: &Value, key: &str) -> bool {
    params.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// A string parameter the command can't do without.
fn req_str(params: &Value, key: &str) -> anyhow::Result<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("missing string param: {key}"))
}

/// A boolean parameter the command can't do without.
fn req_bool(params: &Value, key: &str) -> anyhow::Result<bool> {
    params
        .get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| anyhow::anyhow!("missing bool param: {key}"))
}

/// A list of strings the command can't do without.
fn req_str_array(params: &Value, key: &str) -> anyhow::Result<Vec<String>> {
    params
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("missing array param: {key}"))?
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_string)
                .ok_or_else(|| anyhow::anyhow!("array element is not a string"))
        })
        .collect()
}
