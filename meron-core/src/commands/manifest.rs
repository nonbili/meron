//! The command manifest: every command this layer answers, whether a
//! multi-user server lets a client have it run, the params it reads and the
//! protocol type it answers with, where they are typed. `scripts/protocol/generate.ts` turns it
//! into the hosts' lists (the server's worker commands, the desktop bridge's
//! core commands) and the frontends' command names and result types, through
//! the `protocol_schema` example.

// The params and result types the manifest names, which only the schema
// generator reads.
#[cfg(feature = "schema")]
use super::params::*;
#[cfg(feature = "schema")]
use super::{Folders, SendResult, SyncResult};
#[cfg(feature = "schema")]
use crate::avatar::SenderImage;
#[cfg(feature = "schema")]
use crate::calendar::events::{CalendarItems, EventInput};
#[cfg(feature = "schema")]
use crate::engine::scheduled::{ScheduledContent, ScheduledList};
#[cfg(feature = "schema")]
use crate::protocol::DiscoveredMailSettings;
#[cfg(feature = "schema")]
use crate::search_query::{BuiltSearch, SearchFields};
#[cfg(feature = "schema")]
use crate::store::{
    AccountList, ContactList, RuleCount, RuleList, RuleSource, RuleStatus, TagCounts,
    TagReplacement, TagsSet,
};
#[cfg(feature = "schema")]
use crate::tasks::{TaskLists, TaskPage};
#[cfg(feature = "schema")]
use crate::tls::CertificateProbe;

/// Whether a multi-user server passes a client's request for a command to the
/// user's worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remote {
    /// The worker runs it.
    Allowed,
    /// The server refuses it; the manifest says why.
    Refused,
}

impl Remote {
    /// How the manifest's readers spell it.
    pub fn as_str(self) -> &'static str {
        match self {
            Remote::Allowed => "allowed",
            Remote::Refused => "refused",
        }
    }
}

/// Whether a member may run a command on a mailbox someone else shares with
/// them (`commands/shared.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Members {
    Allowed,
    /// The owner's alone.
    Refused,
    /// Only where the owner lets members delete mail for good.
    Deleting,
}

/// One command of the manifest.
#[derive(Clone, Copy, Debug)]
pub struct Command {
    pub name: &'static str,
    pub remote: Remote,
    pub members: Members,
    /// The schema of its params (`params.rs`), for a generator that
    /// describes what the core reads; none while they are untyped.
    #[cfg(feature = "schema")]
    pub params: Option<fn(&mut schemars::SchemaGenerator) -> schemars::Schema>,
    /// The schema of the protocol type it answers with, for a generator that
    /// describes what the core writes; none while its answer is untyped.
    #[cfg(feature = "schema")]
    pub result: Option<fn(&mut schemars::SchemaGenerator) -> schemars::Schema>,
}

/// `"name" => Remote, Members, Params -> Result;`, `_` for params or a result not
/// typed yet.
macro_rules! manifest {
    ($($name:literal => $remote:ident, $members:ident, $params:tt -> $result:tt;)*) => {
        /// The commands answered here, in the order the frontends list them.
        pub const COMMANDS: &[Command] = &[$(Command {
            name: $name,
            remote: Remote::$remote,
            members: Members::$members,
            #[cfg(feature = "schema")]
            params: manifest!(@schema $params),
            #[cfg(feature = "schema")]
            result: manifest!(@schema $result),
        }),*];
    };
    (@schema _) => { None };
    (@schema $type:ty) => {
        Some(|generator: &mut schemars::SchemaGenerator| generator.subschema_for::<$type>())
    };
}

// A refusal in the second column is what is the owner's to decide for everyone
// (folders, how it sends); settings of the user's own copy are not.
manifest! {
    "account.list" => Allowed, Allowed, NoParams -> AccountList;
    // The account's own settings.
    "account.setImages" => Allowed, Allowed, AccountToggleParams -> _;
    "account.setConversationHtml" => Allowed, Allowed, AccountToggleParams -> _;
    "account.setUnified" => Allowed, Allowed, AccountToggleParams -> _;
    "account.setMuted" => Allowed, Allowed, AccountToggleParams -> _;
    "account.setColor" => Allowed, Allowed, AccountSetColorParams -> _;
    "account.setName" => Allowed, Allowed, AccountSetNameParams -> _;
    "account.setSenderName" => Allowed, Allowed, AccountSetNameParams -> _;
    "account.setSignature" => Allowed, Allowed, AccountSetSignatureParams -> _;
    "account.setSaveSentCopy" => Allowed, Refused, AccountSetSaveSentCopyParams -> _;
    "account.setInviteCalendar" => Allowed, Allowed, AccountSetInviteCalendarParams -> _;
    // A wallpaper is a file on the host.
    "account.setChatWallpaper" => Refused, Refused, AccountSetChatWallpaperParams -> _;
    // A worker syncs no feeds.
    "account.setRSSSyncInterval" => Refused, Refused, AccountSetRssSyncIntervalParams -> _;
    "account.setRSSRetention" => Refused, Refused, AccountSetRssRetentionParams -> _;
    // The worker refuses an alias SMTP server of the user's choosing.
    "account.setAliases" => Allowed, Refused, AccountSetAliasesParams -> _;
    // The server keeps the user's accounts: their order and which are paused
    // are its to change.
    "account.reorder" => Refused, Refused, AccountReorderParams -> _;
    "account.setPaused" => Refused, Refused, AccountToggleParams -> _;
    // The server keeps where an account connects, certificate pins and all
    // (its account.addPassword), and reaches no proxy of the user's choosing.
    "account.setProxy" => Refused, Refused, AccountSetProxyParams -> _;
    "account.setCertPin" => Refused, Refused, AccountSetCertPinParams -> _;
    // A server's certificate, to pin: shown only where the server lets
    // mailboxes be on any server (its anyHostCommands), as its guard allows.
    "account.probeCert" => Refused, Refused, AccountProbeCertParams -> CertificateProbe;
    "account.setAliasSmtp" => Refused, Refused, AccountSetAliasSmtpParams -> _;
    "account.autodiscover" => Refused, Refused, AccountAutodiscoverParams -> DiscoveredMailSettings;
    "mail.folderList" => Allowed, Allowed, MailFolderListParams -> Folders;
    "mail.folderCreate" => Allowed, Refused, MailFolderCreateParams -> _;
    "mail.folderDelete" => Allowed, Refused, MailFolderParams -> _;
    "mail.folderRename" => Allowed, Refused, MailFolderRenameParams -> _;
    // A worker watches no folder and notifies nobody, so opting one in would
    // promise live mail that never comes.
    "mail.folderSetNotify" => Refused, Refused, MailFolderSetNotifyParams -> _;
    "mail.emptyFolder" => Allowed, Deleting, MailFolderParams -> _;
    "mail.markAllRead" => Allowed, Allowed, MailFolderParams -> _;
    "mail.starredItems" => Allowed, Allowed, MailStarredItemsParams -> _;
    "mail.threadList" => Allowed, Allowed, MailThreadListParams -> _;
    "mail.search" => Allowed, Allowed, MailThreadListParams -> _;
    "mail.threadRead" => Allowed, Allowed, MailThreadReadParams -> _;
    "mail.markRead" => Allowed, Allowed, MailMarkReadParams -> _;
    "mail.markStarred" => Allowed, Allowed, MailMarkStarredParams -> _;
    "mail.sync" => Allowed, Allowed, MailSyncParams -> SyncResult;
    "mail.send" => Allowed, Allowed, MailSendParams -> SendResult;
    "mail.react" => Allowed, Allowed, MailReactParams -> _;
    "mail.saveDraft" => Allowed, Allowed, MailSaveDraftParams -> _;
    "mail.discardDraft" => Allowed, Allowed, MailDiscardDraftParams -> _;
    // At Gravatar and DuckDuckGo's icons only, through the worker's network
    // guard; asked only by a user who turned sender images on.
    "avatar.resolve" => Allowed, Allowed, AvatarResolveParams -> SenderImage;
    "mail.rules" => Allowed, Allowed, NoParams -> RuleList;
    "mail.parseRule" => Allowed, Allowed, MailParseRuleParams -> RuleList;
    "mail.ruleSource" => Allowed, Allowed, MailRuleSourceParams -> RuleSource;
    "mail.setRules" => Allowed, Allowed, MailSetRulesParams -> RuleList;
    "mail.ruleMatches" => Allowed, Allowed, MailRuleRunParams -> RuleCount;
    "mail.runRule" => Allowed, Allowed, MailRuleRunParams -> RuleCount;
    "mail.ruleStatus" => Allowed, Allowed, NoParams -> RuleStatus;
    "mail.stopRule" => Allowed, Allowed, MailRuleIdParams -> _;
    "mail.setTags" => Allowed, Allowed, MailSetTagsParams -> TagsSet;
    "mail.tagList" => Allowed, Allowed, NoParams -> TagCounts;
    "mail.replaceTag" => Allowed, Allowed, MailReplaceTagParams -> TagReplacement;
    "mail.delete" => Allowed, Allowed, MailDeleteParams -> _;
    "mail.move" => Allowed, Allowed, MailMoveParams -> _;
    "mail.copy" => Allowed, Allowed, MailMoveParams -> _;
    "mail.archive" => Allowed, Allowed, MailArchiveParams -> _;
    // The outbox: a worker runs no scheduler, so mail kept to send later
    // would never go.
    "scheduled.create" => Refused, Refused, ScheduledCreateParams -> _;
    "scheduled.list" => Refused, Refused, NoParams -> ScheduledList;
    "scheduled.read" => Refused, Refused, ScheduledIdParams -> ScheduledContent;
    "scheduled.reschedule" => Refused, Refused, ScheduledRescheduleParams -> _;
    "scheduled.sendNow" => Refused, Refused, ScheduledRescheduleParams -> _;
    "scheduled.cancel" => Refused, Refused, ScheduledIdParams -> _;
    "scheduled.dismiss" => Refused, Refused, ScheduledIdParams -> _;
    // Boards: the user's own task lists. A worker has no CalDAV or Google
    // account to sync them with.
    "tasks.lists" => Allowed, Allowed, NoParams -> TaskLists;
    "tasks.items" => Allowed, Allowed, TasksItemsParams -> TaskPage;
    "tasks.forThread" => Allowed, Allowed, TasksForThreadParams -> TaskPage;
    "tasks.listCreate" => Allowed, Allowed, TasksListCreateParams -> _;
    "tasks.listRename" => Allowed, Allowed, TasksListRenameParams -> _;
    "tasks.listDelete" => Allowed, Allowed, TasksListParams -> _;
    "tasks.listReorder" => Allowed, Allowed, TasksListReorderParams -> _;
    "tasks.create" => Allowed, Allowed, TasksCreateParams -> _;
    "tasks.update" => Allowed, Allowed, TasksUpdateParams -> _;
    "tasks.setDone" => Allowed, Allowed, TasksSetDoneParams -> _;
    "tasks.delete" => Allowed, Allowed, TasksDeleteParams -> _;
    "tasks.reorder" => Allowed, Allowed, TasksReorderParams -> _;
    "tasks.clearCompleted" => Allowed, Allowed, TasksListParams -> _;
    "tasks.restore" => Allowed, Allowed, RestoreParams -> _;
    // Settings. A worker refuses a proxy of the user's choosing.
    "app.prefsGet" => Allowed, Allowed, AppPrefsGetParams -> _;
    "app.prefsSet" => Allowed, Allowed, AppPrefsSetParams -> _;
    // Contacts: correspondents from the user's own mail, and notes on them.
    "mail.suggestContacts" => Allowed, Allowed, MailSuggestContactsParams -> ContactList;
    "mail.contactThreads" => Allowed, Allowed, MailContactThreadsParams -> _;
    "contacts.noteGet" => Allowed, Allowed, ContactsNoteGetParams -> _;
    "contacts.noteSet" => Allowed, Allowed, ContactsNoteSetParams -> _;
    // The calendar and invitations in mail.
    "calendar.events" => Allowed, Allowed, CalendarEventsParams -> CalendarItems;
    "calendar.get" => Allowed, Allowed, CalendarGetParams -> _;
    "calendar.create" => Allowed, Allowed, EventInput -> _;
    "calendar.update" => Allowed, Allowed, CalendarUpdateParams -> _;
    "calendar.delete" => Allowed, Allowed, CalendarDeleteParams -> _;
    "calendar.restore" => Allowed, Allowed, RestoreParams -> _;
    "invite.addToCalendar" => Allowed, Allowed, InviteParams -> _;
    "invite.removeFromCalendar" => Allowed, Allowed, InviteParams -> _;
    "invite.respond" => Allowed, Allowed, InviteRespondParams -> _;
    // A worker syncs no feeds.
    "rss.addFeed" => Refused, Refused, RssAddFeedParams -> _;
    "rss.removeFeed" => Refused, Refused, RssFeedParams -> _;
    "rss.moveFeed" => Refused, Refused, RssMoveFeedParams -> _;
    "rss.renameFeed" => Refused, Refused, RssRenameFeedParams -> _;
    "rss.setFeedFolder" => Refused, Refused, RssSetFeedFolderParams -> _;
    "rss.feedSettings" => Refused, Refused, RssFeedSettingsParams -> _;
    // Between a search's text and the search form's fields.
    "search.parse" => Allowed, Allowed, SearchParseParams -> SearchFields;
    "search.build" => Allowed, Allowed, SearchBuildParams -> BuiltSearch;
    // Which address a reply goes out as.
    "mail.allocateIdentity" => Allowed, Allowed, MailAllocateIdentityParams -> _;
}

/// The manifest's entry for `name`, if this layer answers it.
pub fn command(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|command| command.name == name)
}

#[cfg(test)]
mod tests {
    use super::COMMANDS;

    #[test]
    fn names_each_command_once() {
        let mut names: Vec<_> = COMMANDS.iter().map(|command| command.name).collect();
        names.sort_unstable();
        let count = names.len();
        names.dedup();
        assert_eq!(names.len(), count, "a command is listed twice");
    }
}
