//! Conversations and messages in Meron's terms, and the changes adapters
//! report to them.
//!
//! Ids of the form `*_id: i64` are Meron's own and stay the same for as long
//! as the row lives. What the service calls something is a `remote_id` or a
//! [`RemoteRef`]. Times are Unix milliseconds.

use serde::{Deserialize, Serialize};

/// A service's name for a message. `scope` is where `id` is unique: empty when
/// that is the whole account.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RemoteRef {
    pub scope: String,
    pub id: String,
}

impl RemoteRef {
    pub fn new(scope: impl Into<String>, id: impl Into<String>) -> Self {
        Self {
            scope: scope.into(),
            id: id.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationKind {
    Direct,
    Group,
    /// Few post, many read.
    Channel,
}

impl ConversationKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Group => "group",
            Self::Channel => "channel",
        }
    }

    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "group" => Self::Group,
            "channel" => Self::Channel,
            _ => Self::Direct,
        }
    }
}

/// What this account may do in one conversation. It belongs to the
/// conversation, not the service: a member of a group may not post in a
/// channel. The service has the last word; these only decide what to offer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capabilities {
    pub send: bool,
    pub send_media: bool,
    pub reply: bool,
    pub edit_own: bool,
    /// Whether that has no time limit here, where the service has one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edit_always: bool,
    pub delete_own: bool,
    pub delete_others: bool,
    /// Whether a message can go here and stay with everyone else.
    pub delete_for_me: bool,
    pub react: bool,
    pub threads: bool,
    /// Whether any message can begin a thread, which is named after it.
    /// Those there are can be read without being allowed to write.
    pub start_threads: bool,
    /// Whether others learn what this account has read.
    pub read_receipts: bool,
    /// Whether what is said there has to stay there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub protected: bool,
}

/// A conversation, or what changed about one. `None` leaves a field as it is,
/// because services tend to send one field at a time.
///
/// A direct conversation without a title goes by the name of the actor with the
/// same `remote_id`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationPatch {
    pub remote_id: String,
    pub kind: Option<ConversationKind>,
    pub title: Option<String>,
    pub unread: Option<i64>,
    pub muted_until: Option<i64>,
    /// Whether to announce only messages that mention this account.
    pub mentions_only: Option<bool>,
    pub pinned: Option<bool>,
    pub archived: Option<bool>,
    /// False once the account has left or was removed.
    pub joined: Option<bool>,
    /// The actor who invited this account, which hasn't answered yet. Empty
    /// once it has.
    pub invited_by: Option<String>,
    /// Whether a stranger began it, and the user hasn't answered them yet.
    pub requested: Option<bool>,
    pub capabilities: Option<Capabilities>,
}

impl ConversationPatch {
    pub fn new(remote_id: impl Into<String>) -> Self {
        Self {
            remote_id: remote_id.into(),
            ..Self::default()
        }
    }
}

/// A person or bot, or what changed about them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActorPatch {
    pub remote_id: String,
    pub name: Option<String>,
    pub username: Option<String>,
    pub is_self: Option<bool>,
    pub is_bot: Option<bool>,
}

impl ActorPatch {
    pub fn new(remote_id: impl Into<String>) -> Self {
        Self {
            remote_id: remote_id.into(),
            ..Self::default()
        }
    }
}

/// A space, workspace, server or folder, with everything in it, in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Container {
    pub remote_id: String,
    pub kind: String,
    pub title: String,
    pub conversations: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum EntityKind {
    Bold,
    Italic,
    Underline,
    Strikethrough,
    Spoiler,
    Code,
    Pre { language: String },
    Quote,
    Link { url: String },
    Mention { actor: String },
}

/// Formatting over `text[start..end]`, in UTF-8 bytes. Entities may overlap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entity {
    pub start: usize,
    pub end: usize,
    pub kind: EntityKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    Photo,
    Video,
    Audio,
    Voice,
    Sticker,
    Animation,
    File,
}

/// An attachment. `source` is whatever the adapter needs to download it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Media {
    pub kind: MediaKind,
    pub source: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub mime: String,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub width: i32,
    #[serde(default)]
    pub height: i32,
    #[serde(default)]
    pub duration_ms: i64,
    /// Whether the sender covered it, to be shown only on request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub spoiler: bool,
}

/// What a link in a message leads to. With nothing but the link, there is
/// nothing to show, and no use in asking again.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinkPreview {
    pub url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub site: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<Media>,
    /// The service is still finding out: to be asked for again.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pending: bool,
}

impl LinkPreview {
    pub fn nothing(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            ..Self::default()
        }
    }

    /// Whether it says more than the link.
    pub fn says_any(&self) -> bool {
        self.picture.is_some() || !self.title.is_empty() || !self.description.is_empty()
    }
}

/// An event in a conversation, for the front-end to put into words.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    /// Such as `joined`, `left` or `renamed`.
    pub kind: String,
    /// Who it is about, besides the sender.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actors: Vec<String>,
    /// A new title, for one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Content {
    /// The words, without markup: what search, notifications and quotes use.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub entities: Vec<Entity>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub media: Vec<Media>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<LinkPreview>,
    /// Something that happened rather than something said.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<Notice>,
    /// Names a kind of message Meron can't show yet, such as `poll`. `text`
    /// has whatever words it came with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unsupported: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forwarded: Option<Forwarded>,
    /// Whether the message has to stay in its conversation.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub protected: bool,
}

/// Where a message was before.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Forwarded {
    /// The person or conversation that said it first, or empty.
    pub author: String,
    /// What they are called, where that is all there is to know.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The message to forward, until that is done: see
    /// [`Offers::forward`](super::adapter::Offers::forward).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub of: Option<Original>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Original {
    pub conversation: String,
    pub message: RemoteRef,
}

impl Content {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    /// All that can be downloaded: the attachments, and after them the picture
    /// of the link's preview.
    pub fn files(&self) -> impl Iterator<Item = &Media> {
        let preview = self.preview.iter();
        let picture = preview.filter_map(|preview| preview.picture.as_ref());
        self.media.iter().chain(picture)
    }

    /// The message that the service is to forward, rather than get anew.
    pub fn original(&self) -> Option<&Original> {
        self.forwarded.as_ref()?.of.as_ref()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageState {
    #[default]
    Ok,
    /// End-to-end encrypted, and the key hasn't arrived.
    Undecryptable,
    /// Ours, not yet on the service.
    Pending,
    /// Ours, refused by the service.
    Failed,
    /// Ours, and nobody can tell whether it was sent. Only the user may decide
    /// to send it again.
    Uncertain,
}

impl MessageState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Undecryptable => "undecryptable",
            Self::Pending => "pending",
            Self::Failed => "failed",
            Self::Uncertain => "uncertain",
        }
    }

    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "undecryptable" => Self::Undecryptable,
            "pending" => Self::Pending,
            "failed" => Self::Failed,
            "uncertain" => Self::Uncertain,
            _ => Self::Ok,
        }
    }
}

/// A message as the service has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteMessage {
    pub conversation: String,
    /// Every name the service has for it. Empty when it has none, and then
    /// Meron can't recognize a second copy.
    pub refs: Vec<RemoteRef>,
    /// The transaction it was sent with, when this account sent it and the
    /// service says so.
    pub txn: Option<String>,
    pub sender: Option<String>,
    pub outgoing: bool,
    /// Just delivered, by a service that delivers only what is new. It is
    /// unread even if something newer is already here, such as a message this
    /// account sent meanwhile. Without this, only the newest message is.
    pub live: bool,
    /// Whether it is addressed to this account among others.
    #[serde(default)]
    pub mentions_me: bool,
    /// Order within the conversation: any numbers that grow with it.
    pub position: i64,
    /// When it was sent, or received when the service doesn't say.
    pub date: i64,
    pub thread: Option<String>,
    pub reply_to: Option<RemoteRef>,
    /// Grows with each edit, so an old copy can't replace a newer one.
    pub revision: i64,
    /// Whether to show it as edited: some services revise messages on their own.
    pub edited: bool,
    pub undecryptable: bool,
    pub content: Content,
    pub expires_at: Option<i64>,
    /// Goes this long after this account reads it, in milliseconds.
    pub expires_after: Option<i64>,
}

impl RemoteMessage {
    pub fn new(
        conversation: impl Into<String>,
        position: i64,
        date: i64,
        content: Content,
    ) -> Self {
        Self {
            conversation: conversation.into(),
            refs: Vec::new(),
            txn: None,
            sender: None,
            outgoing: false,
            live: false,
            mentions_me: false,
            position,
            date,
            thread: None,
            reply_to: None,
            revision: 0,
            edited: false,
            undecryptable: false,
            content,
            expires_at: None,
            expires_after: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactionTotal {
    pub key: String,
    pub count: i64,
    pub mine: bool,
}

/// One thing that happened on the service. Applying a change twice must leave
/// the store as applying it once, except for messages without refs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Conversation(ConversationPatch),
    /// A change to a conversation, to drop when it isn't stored. Services
    /// mention conversations the account isn't part of.
    ConversationUpdated(ConversationPatch),
    /// An invitation was turned down or taken back. The conversation goes,
    /// as one that isn't joined, unless it has messages from before.
    InvitationEnded(String),
    /// The user left a conversation from here. It goes until the account is
    /// in it again, or invited to it, and has its messages then.
    ConversationLeft(String),
    Actor(ActorPatch),
    /// What a person or conversation looks like: the adapter's name for the
    /// picture, or empty for none. `None` if it may be another one now.
    Picture {
        of: String,
        source: Option<String>,
    },
    Container(Container),
    ContainerRemoved(String),
    /// A new message, or a newer copy of one.
    Message(RemoteMessage),
    /// A newer copy of a message, to drop when the message isn't stored:
    /// adding it alone would leave a hole nobody knows about.
    MessageUpdated(RemoteMessage),
    /// An edit that carries only the new content.
    Edited {
        target: RemoteRef,
        revision: i64,
        content: Content,
    },
    /// The service goes on to call `target` this as well, as when an edit has
    /// an id of its own.
    AlsoNamed {
        target: RemoteRef,
        name: RemoteRef,
    },
    Deleted(Vec<RemoteRef>),
    /// The one reaction `actor` now has to a message, for services that allow
    /// one each. `None` takes it back.
    ReactionSet {
        target: RemoteRef,
        actor: String,
        key: Option<String>,
    },
    Reacted {
        target: RemoteRef,
        actor: String,
        key: String,
        added: bool,
    },
    /// Every reaction to a message, for services that send counts. Without
    /// `mine_known`, the counts don't say which are this account's.
    ReactionTotals {
        target: RemoteRef,
        totals: Vec<ReactionTotal>,
        mine_known: bool,
    },
    /// `reader` is an actor, the conversation itself for "somebody else", or
    /// `None` for this account. Never moves back.
    Read {
        conversation: String,
        reader: Option<String>,
        position: i64,
    },
    /// How much was unread at one moment, when everything up to `until` had
    /// been sent and this account had read up to `read`. More may have
    /// happened, and been stored, since. Without `until`, it isn't known which
    /// of the stored messages are in the count.
    Unread {
        conversation: String,
        count: i64,
        read: i64,
        until: Option<i64>,
    },
    /// Messages strictly between the positions are missing. `None` is open
    /// ended.
    Gap {
        conversation: String,
        after: Option<i64>,
        before: Option<i64>,
    },
    /// Everything from `from` to `to`, inclusive, is now stored. `None`
    /// reaches the start or the newest message.
    GapFilled {
        conversation: String,
        from: Option<i64>,
        to: Option<i64>,
    },
}

/// What the user asked for, with messages named the service's way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    Send {
        conversation: String,
        content: Content,
        reply_to: Option<RemoteRef>,
        thread: Option<String>,
    },
    Edit {
        conversation: String,
        target: RemoteRef,
        content: Content,
    },
    Delete {
        conversation: String,
        targets: Vec<RemoteRef>,
        for_everyone: bool,
    },
    React {
        conversation: String,
        target: RemoteRef,
        key: String,
        added: bool,
    },
    MarkRead {
        conversation: String,
        position: i64,
    },
}

impl Command {
    pub fn conversation(&self) -> &str {
        match self {
            Self::Send { conversation, .. }
            | Self::Edit { conversation, .. }
            | Self::Delete { conversation, .. }
            | Self::React { conversation, .. }
            | Self::MarkRead { conversation, .. } => conversation,
        }
    }
}
