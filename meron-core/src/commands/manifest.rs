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
use crate::calendar::events::{CalendarItems, EventDetails, EventInput, GuestSender};
#[cfg(feature = "schema")]
use crate::chat::view::{
    ChatAccounts, ChatFile, ChatHits, ChatJoined, ChatList, ChatMembers, ChatPage, ChatSignInStep,
    ChatVerifyStep,
};
#[cfg(feature = "schema")]
use crate::engine::scheduled::{ScheduledContent, ScheduledList};
#[cfg(feature = "schema")]
use crate::protocol::DiscoveredMailSettings;
#[cfg(feature = "schema")]
use crate::search_query::{BuiltSearch, SearchFields};
#[cfg(feature = "schema")]
use crate::store::{
    AccountList, ContactList, PeopleList, RuleCount, RuleList, RuleSource, RuleStatus, TagCounts,
    TagReplacement, TagsSet,
};
#[cfg(feature = "schema")]
use crate::tasks::{TaskLists, TaskPage};
#[cfg(feature = "schema")]
use crate::thread_read::PersonPage;
#[cfg(feature = "schema")]
use crate::tls::CertificateProbe;

/// Whether a multi-user server passes a client's request for a command to the
/// user's worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remote {
    /// The worker runs it.
    Allowed,
    /// The user's chat process runs it, on a server that offers chat; any
    /// other refuses it.
    Chat,
    /// The server refuses it; the manifest says why.
    Refused,
}

impl Remote {
    /// How the manifest's readers spell it.
    pub fn as_str(self) -> &'static str {
        match self {
            Remote::Allowed => "allowed",
            Remote::Chat => "chat",
            Remote::Refused => "refused",
        }
    }
}

/// One command of the manifest.
#[derive(Clone, Copy, Debug)]
pub struct Command {
    pub name: &'static str,
    pub remote: Remote,
    /// The schema of its params (`params.rs`), for a generator that
    /// describes what the core reads; none while they are untyped.
    #[cfg(feature = "schema")]
    pub params: Option<fn(&mut schemars::SchemaGenerator) -> schemars::Schema>,
    /// The schema of the protocol type it answers with, for a generator that
    /// describes what the core writes; none while its answer is untyped.
    #[cfg(feature = "schema")]
    pub result: Option<fn(&mut schemars::SchemaGenerator) -> schemars::Schema>,
}

/// `"name" => Remote, Params -> Result;`, `_` for params or a result not
/// typed yet.
macro_rules! manifest {
    ($($name:literal => $remote:ident, $params:tt -> $result:tt;)*) => {
        /// The commands answered here, in the order the frontends list them.
        pub const COMMANDS: &[Command] = &[$(Command {
            name: $name,
            remote: Remote::$remote,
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

manifest! {
    "account.list" => Allowed, NoParams -> AccountList;
    // The account's own settings.
    "account.setImages" => Allowed, AccountToggleParams -> _;
    "account.setConversationHtml" => Allowed, AccountToggleParams -> _;
    "account.setUnified" => Allowed, AccountToggleParams -> _;
    "account.setMuted" => Allowed, AccountToggleParams -> _;
    "account.setColor" => Allowed, AccountSetColorParams -> _;
    "account.setName" => Allowed, AccountSetNameParams -> _;
    "account.setSenderName" => Allowed, AccountSetNameParams -> _;
    "account.setSignature" => Allowed, AccountSetSignatureParams -> _;
    "account.setSaveSentCopy" => Allowed, AccountSetSaveSentCopyParams -> _;
    "account.setInviteCalendar" => Allowed, AccountSetInviteCalendarParams -> _;
    "account.setComposeDefaults" => Allowed, AccountSetComposeDefaultsParams -> _;
    // A wallpaper is a file on the host.
    "account.setChatWallpaper" => Refused, AccountSetChatWallpaperParams -> _;
    "account.setRSSSyncInterval" => Allowed, AccountSetRssSyncIntervalParams -> _;
    "account.setRSSRetention" => Allowed, AccountSetRssRetentionParams -> _;
    // The worker refuses an alias SMTP server of the user's choosing.
    "account.setAliases" => Allowed, AccountSetAliasesParams -> _;
    // The server keeps the user's accounts: their order and which are paused
    // are its to change.
    "account.reorder" => Refused, AccountReorderParams -> _;
    "account.setPaused" => Refused, AccountToggleParams -> _;
    // The server keeps where an account connects, certificate pins and all
    // (its account.addPassword), and reaches no proxy of the user's choosing.
    "account.setProxy" => Refused, AccountSetProxyParams -> _;
    "account.setCertPin" => Refused, AccountSetCertPinParams -> _;
    // A server's certificate, to pin: shown only where the server lets
    // mailboxes be on any server (its anyHostCommands), as its guard allows.
    "account.probeCert" => Refused, AccountProbeCertParams -> CertificateProbe;
    "account.setAliasSmtp" => Refused, AccountSetAliasSmtpParams -> _;
    "account.autodiscover" => Refused, AccountAutodiscoverParams -> DiscoveredMailSettings;
    "mail.folderList" => Allowed, MailFolderListParams -> Folders;
    "mail.folderCreate" => Allowed, MailFolderCreateParams -> _;
    "mail.folderDelete" => Allowed, MailFolderParams -> _;
    "mail.folderRename" => Allowed, MailFolderRenameParams -> _;
    // A worker watches no folder and notifies nobody, so opting one in would
    // promise live mail that never comes.
    "mail.folderSetNotify" => Refused, MailFolderSetNotifyParams -> _;
    "mail.emptyFolder" => Allowed, MailFolderParams -> _;
    "mail.markAllRead" => Allowed, MailFolderParams -> _;
    "mail.starredItems" => Allowed, MailStarredItemsParams -> _;
    "mail.threadList" => Allowed, MailThreadListParams -> _;
    "mail.search" => Allowed, MailThreadListParams -> _;
    "mail.threadRead" => Allowed, MailThreadReadParams -> _;
    "mail.markRead" => Allowed, MailMarkReadParams -> _;
    "mail.markStarred" => Allowed, MailMarkStarredParams -> _;
    "mail.sync" => Allowed, MailSyncParams -> SyncResult;
    "mail.send" => Allowed, MailSendParams -> SendResult;
    "mail.react" => Allowed, MailReactParams -> _;
    "mail.saveDraft" => Allowed, MailSaveDraftParams -> _;
    "mail.discardDraft" => Allowed, MailDiscardDraftParams -> _;
    // At Gravatar and DuckDuckGo's icons only, through the worker's network
    // guard; asked only by a user who turned sender images on.
    "avatar.resolve" => Allowed, AvatarResolveParams -> SenderImage;
    "mail.rules" => Allowed, NoParams -> RuleList;
    "mail.parseRule" => Allowed, MailParseRuleParams -> RuleList;
    "mail.ruleSource" => Allowed, MailRuleSourceParams -> RuleSource;
    "mail.setRules" => Allowed, MailSetRulesParams -> RuleList;
    "mail.ruleMatches" => Allowed, MailRuleRunParams -> RuleCount;
    "mail.runRule" => Allowed, MailRuleRunParams -> RuleCount;
    "mail.ruleStatus" => Allowed, NoParams -> RuleStatus;
    "mail.stopRule" => Allowed, MailRuleIdParams -> _;
    "mail.setTags" => Allowed, MailSetTagsParams -> TagsSet;
    "mail.setMuted" => Allowed, MailSetMutedParams -> _;
    "mail.tagList" => Allowed, NoParams -> TagCounts;
    "mail.replaceTag" => Allowed, MailReplaceTagParams -> TagReplacement;
    "mail.delete" => Allowed, MailDeleteParams -> _;
    "mail.move" => Allowed, MailMoveParams -> _;
    "mail.copy" => Allowed, MailMoveParams -> _;
    "mail.archive" => Allowed, MailArchiveParams -> _;
    // The outbox. A worker runs no scheduler: the server's has it send what
    // is due (`worker.outboxRun`), and refuses to queue mail where it runs none.
    "scheduled.create" => Allowed, ScheduledCreateParams -> _;
    "scheduled.list" => Allowed, NoParams -> ScheduledList;
    "scheduled.read" => Allowed, ScheduledIdParams -> ScheduledContent;
    "scheduled.reschedule" => Allowed, ScheduledRescheduleParams -> _;
    "scheduled.sendNow" => Allowed, ScheduledRescheduleParams -> _;
    "scheduled.cancel" => Allowed, ScheduledIdParams -> _;
    "scheduled.dismiss" => Allowed, ScheduledIdParams -> _;
    // Chat accounts stay connected, which a worker that comes and goes can't.
    // Where the administrator offers chat, a process of the user's own runs
    // them; it holds the keys to their chats on the server.
    "chat.accounts" => Chat, NoParams -> ChatAccounts;
    "chat.signIn" => Chat, ChatSignInParams -> ChatSignInStep;
    "chat.signOut" => Chat, ChatSignOutParams -> _;
    "chat.list" => Chat, ChatListParams -> ChatList;
    "chat.messages" => Chat, ChatMessagesParams -> ChatPage;
    "chat.fetch" => Chat, ChatFetchParams -> _;
    "chat.join" => Chat, ChatJoinParams -> ChatJoined;
    "chat.writeTo" => Chat, ChatWriteToParams -> ChatJoined;
    "chat.answerInvitation" => Chat, ChatAnswerParams -> _;
    "chat.members" => Chat, ChatMembersParams -> ChatMembers;
    "chat.typing" => Chat, ChatTypingParams -> _;
    "chat.set" => Chat, ChatSetParams -> _;
    "chat.setAccount" => Chat, ChatSetAccountParams -> _;
    "chat.leave" => Chat, ChatLeaveParams -> _;
    "chat.verify" => Chat, ChatVerifyParams -> ChatVerifyStep;
    "chat.search" => Chat, ChatSearchParams -> ChatHits;
    "chat.download" => Chat, ChatDownloadParams -> ChatFile;
    "chat.send" => Chat, ChatSendParams -> _;
    "chat.saveDraft" => Chat, ChatSaveDraftParams -> _;
    "chat.forward" => Chat, ChatForwardParams -> _;
    "chat.edit" => Chat, ChatEditParams -> _;
    "chat.delete" => Chat, ChatDeleteParams -> _;
    "chat.react" => Chat, ChatReactParams -> _;
    "chat.markRead" => Chat, ChatMessageParams -> _;
    "chat.resend" => Chat, ChatMessageParams -> _;
    "chat.discard" => Chat, ChatMessageParams -> _;
    // Boards: the user's own task lists. A worker has no CalDAV or Google
    // account to sync them with.
    "tasks.lists" => Allowed, NoParams -> TaskLists;
    "tasks.items" => Allowed, TasksItemsParams -> TaskPage;
    "tasks.forThread" => Allowed, TasksForThreadParams -> TaskPage;
    "tasks.listCreate" => Allowed, TasksListCreateParams -> _;
    "tasks.listRename" => Allowed, TasksListRenameParams -> _;
    "tasks.listDelete" => Allowed, TasksListParams -> _;
    "tasks.listReorder" => Allowed, TasksListReorderParams -> _;
    "tasks.create" => Allowed, TasksCreateParams -> _;
    "tasks.update" => Allowed, TasksUpdateParams -> _;
    "tasks.setDone" => Allowed, TasksSetDoneParams -> _;
    "tasks.delete" => Allowed, TasksDeleteParams -> _;
    "tasks.reorder" => Allowed, TasksReorderParams -> _;
    "tasks.clearCompleted" => Allowed, TasksListParams -> _;
    "tasks.restore" => Allowed, RestoreParams -> _;
    // Settings. A worker refuses a proxy of the user's choosing.
    "app.prefsGet" => Allowed, AppPrefsGetParams -> _;
    "app.prefsSet" => Allowed, AppPrefsSetParams -> _;
    // Contacts: correspondents from the user's own mail, and notes on them.
    "mail.suggestContacts" => Allowed, MailSuggestContactsParams -> ContactList;
    "mail.contactThreads" => Allowed, MailContactThreadsParams -> _;
    "mail.markPeopleRead" => Allowed, MailMarkPeopleReadParams -> _;
    "mail.movePerson" => Allowed, MailMovePersonParams -> _;
    "mail.people" => Allowed, MailPeopleParams -> PeopleList;
    "mail.personMessages" => Allowed, MailPersonMessagesParams -> PersonPage;
    "contacts.noteGet" => Allowed, ContactsNoteGetParams -> _;
    "contacts.noteSet" => Allowed, ContactsNoteSetParams -> _;
    // The calendar and invitations in mail.
    "calendar.events" => Allowed, CalendarEventsParams -> CalendarItems;
    "calendar.get" => Allowed, CalendarGetParams -> EventDetails;
    "calendar.guestSender" => Allowed, CalendarGuestSenderParams -> GuestSender;
    "calendar.create" => Allowed, EventInput -> _;
    "calendar.update" => Allowed, CalendarUpdateParams -> _;
    "calendar.delete" => Allowed, CalendarDeleteParams -> _;
    "calendar.restore" => Allowed, RestoreParams -> _;
    "invite.addToCalendar" => Allowed, InviteParams -> _;
    "invite.removeFromCalendar" => Allowed, InviteParams -> _;
    "invite.respond" => Allowed, InviteRespondParams -> _;
    // A feed account's feeds, which a worker fetches as the server's guard allows.
    "rss.addFeed" => Allowed, RssAddFeedParams -> _;
    "rss.removeFeed" => Allowed, RssFeedParams -> _;
    "rss.moveFeed" => Allowed, RssMoveFeedParams -> _;
    "rss.renameFeed" => Allowed, RssRenameFeedParams -> _;
    "rss.setFeedFolder" => Allowed, RssSetFeedFolderParams -> _;
    "rss.feedSettings" => Allowed, RssFeedSettingsParams -> _;
    // Between a search's text and the search form's fields.
    "search.parse" => Allowed, SearchParseParams -> SearchFields;
    "search.build" => Allowed, SearchBuildParams -> BuiltSearch;
    // Which address a reply goes out as.
    "mail.allocateIdentity" => Allowed, MailAllocateIdentityParams -> _;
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
