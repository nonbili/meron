//! The command manifest: every command this layer answers, whether a
//! multi-user server lets a client have it run, and the protocol type it
//! answers with where it has one. `scripts/protocol/generate.ts` turns it
//! into the hosts' lists (the server's worker commands, the desktop bridge's
//! core commands) and the frontends' command names and result types, through
//! the `protocol_schema` example.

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

/// One command of the manifest.
#[derive(Clone, Copy, Debug)]
pub struct Command {
    pub name: &'static str,
    pub remote: Remote,
    /// The schema of the protocol type it answers with; none while its answer
    /// is untyped.
    #[cfg(feature = "schema")]
    pub result: Option<fn(&mut schemars::SchemaGenerator) -> schemars::Schema>,
}

macro_rules! manifest {
    ($($name:literal => $remote:ident $(, $result:ty)?;)*) => {
        /// The commands answered here, in the order the frontends list them.
        pub const COMMANDS: &[Command] = &[$(Command {
            name: $name,
            remote: Remote::$remote,
            #[cfg(feature = "schema")]
            result: manifest!(@result $($result)?),
        }),*];
    };
    (@result) => { None };
    (@result $result:ty) => {
        Some(|generator: &mut schemars::SchemaGenerator| generator.subschema_for::<$result>())
    };
}

manifest! {
    "account.list" => Allowed, crate::store::AccountList;
    // The account's own settings.
    "account.setImages" => Allowed;
    "account.setConversationHtml" => Allowed;
    "account.setUnified" => Allowed;
    "account.setMuted" => Allowed;
    "account.setColor" => Allowed;
    "account.setName" => Allowed;
    "account.setSenderName" => Allowed;
    "account.setSignature" => Allowed;
    "account.setSaveSentCopy" => Allowed;
    "account.setInviteCalendar" => Allowed;
    // A wallpaper is a file on the host.
    "account.setChatWallpaper" => Refused;
    // A worker syncs no feeds.
    "account.setRSSSyncInterval" => Refused;
    "account.setRSSRetention" => Refused;
    // The worker refuses an alias SMTP server of the user's choosing.
    "account.setAliases" => Allowed;
    // The server keeps the user's accounts: their order and which are paused
    // are its to change.
    "account.reorder" => Refused;
    "account.setPaused" => Refused;
    // Where an account connects is the server's administrator's choice.
    "account.setProxy" => Refused;
    "account.setCertPin" => Refused;
    "account.probeCert" => Refused, crate::tls::CertificateProbe;
    "account.setAliasSmtp" => Refused;
    "account.autodiscover" => Refused, crate::protocol::DiscoveredMailSettings;
    "mail.folderList" => Allowed, super::Folders;
    "mail.folderCreate" => Allowed;
    "mail.folderDelete" => Allowed;
    "mail.folderRename" => Allowed;
    // A worker watches no folder and notifies nobody, so opting one in would
    // promise live mail that never comes.
    "mail.folderSetNotify" => Refused;
    "mail.emptyFolder" => Allowed;
    "mail.markAllRead" => Allowed;
    "mail.starredItems" => Allowed;
    "mail.threadList" => Allowed;
    "mail.search" => Allowed;
    "mail.threadRead" => Allowed;
    "mail.markRead" => Allowed;
    "mail.markStarred" => Allowed;
    "mail.sync" => Allowed, super::SyncResult;
    "mail.send" => Allowed, super::SendResult;
    "mail.saveDraft" => Allowed;
    "mail.discardDraft" => Allowed;
    // It would have the server look up its users' correspondents at Gravatar
    // and DuckDuckGo.
    "avatar.resolve" => Refused, crate::avatar::SenderImage;
    "mail.rules" => Allowed, crate::store::RuleList;
    "mail.parseRule" => Allowed, crate::store::RuleList;
    "mail.ruleSource" => Allowed, crate::store::RuleSource;
    "mail.setRules" => Allowed, crate::store::RuleList;
    "mail.ruleMatches" => Allowed, crate::store::RuleCount;
    "mail.runRule" => Allowed, crate::store::RuleCount;
    "mail.ruleStatus" => Allowed, crate::store::RuleStatus;
    "mail.stopRule" => Allowed;
    "mail.setTags" => Allowed, crate::store::TagsSet;
    "mail.tagList" => Allowed, crate::store::TagCounts;
    "mail.replaceTag" => Allowed, crate::store::TagReplacement;
    "mail.delete" => Allowed;
    "mail.move" => Allowed;
    "mail.copy" => Allowed;
    "mail.archive" => Allowed;
    // The outbox: a worker runs no scheduler, so mail kept to send later
    // would never go.
    "scheduled.create" => Refused;
    "scheduled.list" => Refused, crate::engine::scheduled::ScheduledList;
    "scheduled.read" => Refused, crate::engine::scheduled::ScheduledContent;
    "scheduled.reschedule" => Refused;
    "scheduled.sendNow" => Refused;
    "scheduled.cancel" => Refused;
    "scheduled.dismiss" => Refused;
    // Boards: the user's own task lists. A worker has no CalDAV or Google
    // account to sync them with.
    "tasks.lists" => Allowed, crate::tasks::TaskLists;
    "tasks.items" => Allowed, crate::tasks::TaskPage;
    "tasks.forThread" => Allowed, crate::tasks::TaskPage;
    "tasks.listCreate" => Allowed;
    "tasks.listRename" => Allowed;
    "tasks.listDelete" => Allowed;
    "tasks.listReorder" => Allowed;
    "tasks.create" => Allowed;
    "tasks.update" => Allowed;
    "tasks.setDone" => Allowed;
    "tasks.delete" => Allowed;
    "tasks.reorder" => Allowed;
    "tasks.clearCompleted" => Allowed;
    "tasks.restore" => Allowed;
    // Settings. A worker refuses a proxy of the user's choosing.
    "app.prefsGet" => Allowed;
    "app.prefsSet" => Allowed;
    // Contacts: correspondents from the user's own mail, and notes on them.
    "mail.suggestContacts" => Allowed, crate::store::ContactList;
    "mail.contactThreads" => Allowed;
    "contacts.noteGet" => Allowed;
    "contacts.noteSet" => Allowed;
    // The calendar and invitations in mail.
    "calendar.events" => Allowed, crate::calendar::events::CalendarItems;
    "calendar.get" => Allowed;
    "calendar.create" => Allowed;
    "calendar.update" => Allowed;
    "calendar.delete" => Allowed;
    "calendar.restore" => Allowed;
    "invite.addToCalendar" => Allowed;
    "invite.removeFromCalendar" => Allowed;
    "invite.respond" => Allowed;
    // A worker syncs no feeds.
    "rss.addFeed" => Refused;
    "rss.removeFeed" => Refused;
    "rss.moveFeed" => Refused;
    "rss.renameFeed" => Refused;
    "rss.setFeedFolder" => Refused;
    "rss.feedSettings" => Refused;
    // Between a search's text and the search form's fields.
    "search.parse" => Allowed, crate::search_query::SearchFields;
    "search.build" => Allowed, crate::search_query::BuiltSearch;
    // Which address a reply goes out as.
    "mail.allocateIdentity" => Allowed;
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
