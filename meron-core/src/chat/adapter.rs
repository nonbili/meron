//! What a chat service implements.

use anyhow::{Result, bail};
use async_trait::async_trait;
use std::path::Path;
use std::sync::Arc;

use super::model::{Change, Command, LinkPreview, Media, RemoteRef};
use super::store::{ChatStore, PrivateWrite};

/// Who remembers how far syncing got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncMode {
    /// Meron: resuming from the last committed checkpoint replays everything
    /// after it.
    Checkpoint,
    /// The service's own library, in its own store. A checkpoint only says how
    /// much of that store Meron has read, so changes can come again.
    Library,
    /// The service: it keeps what arrives until told that Meron has stored it,
    /// so changes can come again.
    Queue,
    /// Nobody: what happens while disconnected is gone, unless the service has
    /// history to ask for.
    LiveOnly,
}

/// What sending the same [`Prepared`] twice does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// The service recognizes the repeat, so trying again is safe.
    Deduplicated,
    /// It would send twice, but [`ChatAdapter::reconcile`] can find out
    /// whether the first try arrived.
    Reconcilable,
    /// It would send twice and nobody can tell. Never repeated without the
    /// user asking.
    BestEffort,
}

impl Delivery {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Deduplicated => "deduplicated",
            Self::Reconcilable => "reconcilable",
            Self::BestEffort => "best_effort",
        }
    }

    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "deduplicated" => Self::Deduplicated,
            "reconcilable" => Self::Reconcilable,
            _ => Self::BestEffort,
        }
    }
}

/// A command with the identity it goes out under. Stored before the first try,
/// so every try is the same request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub txn: String,
    pub command: Command,
    pub delivery: Delivery,
    /// The adapter's own, such as Telegram's `random_id`.
    pub identity: Vec<u8>,
}

/// A sent message's place on the service.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Receipt {
    pub refs: Vec<RemoteRef>,
    pub position: Option<i64>,
    pub date: Option<i64>,
    pub expires_at: Option<i64>,
    /// What else to store, for services that tell only the account's other
    /// devices what this one did.
    pub changes: Vec<Change>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Confirmed(Receipt),
    /// It arrived, and syncing will bring the message with its `txn`.
    Accepted,
    /// It did not arrive; try again after this many milliseconds.
    RetryAfter(i64),
    /// The service said no, for this reason.
    Rejected(String),
    /// It may or may not have arrived.
    Uncertain,
}

/// Work recorded with the batch that made it necessary, and kept until a
/// batch lists its key as finished. A job with the key of an unfinished one
/// replaces it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryJob {
    pub key: String,
    pub payload: Vec<u8>,
}

/// Changes that are stored together or not at all.
#[derive(Debug, Clone, Default)]
pub struct ChangeBatch {
    pub changes: Vec<Change>,
    /// Where to resume once these changes are stored. `None` leaves it.
    pub checkpoint: Option<Vec<u8>>,
    pub private: Vec<PrivateWrite>,
    pub jobs: Vec<RecoveryJob>,
    pub finished_jobs: Vec<String>,
}

impl ChangeBatch {
    pub fn new(changes: Vec<Change>) -> Self {
        Self {
            changes,
            ..Self::default()
        }
    }

    pub fn checkpoint(mut self, checkpoint: impl Into<Vec<u8>>) -> Self {
        self.checkpoint = Some(checkpoint.into());
        self
    }
}

/// Things worth showing now and not worth storing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ephemeral {
    Typing { conversation: String, actor: String },
}

/// Where an adapter hands over what it received. Belongs to one run of the
/// account: after a restart, an older sink's batches are refused.
#[derive(Clone)]
pub struct Sink {
    pub(crate) store: Arc<ChatStore>,
    pub(crate) generation: i64,
}

impl Sink {
    /// Store a batch. Take the next step only once this returns: on an error,
    /// drop everything held in memory and return the error, and the account
    /// starts again from the last batch that was stored.
    pub async fn commit(&self, batch: ChangeBatch) -> Result<()> {
        let store = self.store.clone();
        let generation = self.generation;
        tokio::task::spawn_blocking(move || store.commit(generation, batch)).await?
    }

    pub fn ephemeral(&self, event: Ephemeral) {
        self.store.notify(super::store::ChatEvent::Ephemeral(event));
    }
}

/// What an account looks like on its service, compared to what is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picture {
    Same,
    /// It has none.
    Without,
    New {
        /// Tells it from the ones before and after it.
        id: String,
        image: Vec<u8>,
    },
}

/// Whether the account's other devices, and those it writes to, can know that
/// this session is really the account's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Trust {
    /// The service or the account has no such thing.
    #[default]
    None,
    Unverified,
    /// Another device of the account asks to compare.
    Asked,
    Verified,
}

impl Trust {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Unverified => "unverified",
            Self::Asked => "asked",
            Self::Verified => "verified",
        }
    }
}

/// What the user does to have this session trusted.
#[derive(Clone, PartialEq, Eq)]
pub enum VerifyInput {
    /// Compare with another device: the one that asks, if one does.
    Start,
    Poll,
    /// Both show the same.
    Same,
    Different,
    Cancel,
    /// Use the account's recovery key instead.
    Key(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyStep {
    /// Nothing is going on.
    Idle,
    /// The other device has yet to answer.
    Waiting,
    /// Whether the other device shows these: a picture each, and its name.
    Compare(Vec<(String, String)>),
    /// The user has yet to say so on the other device.
    Confirming,
    Done,
    Cancelled(String),
    WrongKey,
    /// The key opens older messages, but there is nothing to vouch for this
    /// device with.
    OnlyUnlocked,
}

/// What the user does about a conversation as a whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// By an address or a link, of a group or of a person to write to.
    Join {
        address: String,
    },
    /// Show the chat with somebody, by the actor they are, and begin it if there
    /// is none. A name that is a mention by itself will do as well.
    WriteTo {
        actor: String,
    },
    /// An invitation or a stranger's request, by its conversation.
    Accept {
        conversation: String,
    },
    Decline {
        conversation: String,
        /// Whether to hear nothing from there again. Only for requests.
        block: bool,
    },
    /// Until it is undone.
    Mute {
        conversation: String,
        muted: bool,
    },
    Pin {
        conversation: String,
        pinned: bool,
    },
    Archive {
        conversation: String,
        archived: bool,
    },
    Leave {
        conversation: String,
    },
}

/// What [`ChatAdapter::act`] does, besides answering invitations.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Offers {
    pub join: bool,
    pub mute: bool,
    pub pin: bool,
    pub archive: bool,
    /// Groups and channels.
    pub leave: bool,
    /// Chats with one person as well.
    pub leave_direct: bool,
    /// Messages can have links under other words, and quotes, in them.
    pub blocks: bool,
    /// It forwards messages itself: those sent with [`Content::original`].
    pub forward: bool,
    /// How long after sending a message it can be edited, in milliseconds, where
    /// there is a limit. It isn't for notes to oneself, or where
    /// [`Capabilities::edit_always`] is set.
    ///
    /// [`Capabilities::edit_always`]: super::model::Capabilities::edit_always
    pub edit_for: Option<i64>,
    /// The same for deleting one's own for everyone, except in notes to oneself.
    pub delete_for: Option<i64>,
}

/// Somebody in a conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Member {
    /// As an actor.
    pub id: String,
    pub name: String,
    /// What tells them from others of that name, if anything does.
    pub handle: String,
    /// Whether `@` and the handle are a mention, with no need to say whose.
    pub handle_is_enough: bool,
}

/// What the sign-in screen shows next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthStep {
    /// Another device scans this. Ask again with [`AuthInput::Poll`] to learn
    /// whether it did, and for a fresh code after `expires_at`.
    Qr {
        payload: String,
        expires_at: i64,
    },
    Server,
    Phone,
    Username {
        /// Whether [`AuthInput::Browser`] is another way.
        browser: bool,
    },
    /// A code was sent; `hint` says where.
    Code {
        hint: String,
        /// In how many seconds [`AuthInput::Resend`] may ask for another, if it
        /// may at all.
        resend_after: Option<u32>,
    },
    Password {
        hint: String,
        /// Whether [`AuthInput::Browser`] is another way.
        browser: bool,
    },
    /// Open this. Ask with [`AuthInput::Poll`] whether it is done, or come back
    /// with the address it ended at in [`AuthInput::Callback`].
    Browser {
        url: String,
    },
    Done {
        remote_id: String,
        name: String,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub enum AuthInput {
    Start,
    /// Use a QR code instead, where the service offers one.
    Qr,
    /// Sign in on a web page instead, where the service offers one.
    Browser,
    Poll,
    Server(String),
    Phone(String),
    Username(String),
    Code(String),
    /// Send another code, perhaps in another way.
    Resend,
    Password(String),
    Callback(String),
}

/// Never prints what was typed: codes and passwords must not reach a log.
impl std::fmt::Debug for AuthInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Start => "Start",
            Self::Qr => "Qr",
            Self::Browser => "Browser",
            Self::Poll => "Poll",
            Self::Server(_) => "Server(..)",
            Self::Phone(_) => "Phone(..)",
            Self::Username(_) => "Username(..)",
            Self::Code(_) => "Code(..)",
            Self::Resend => "Resend",
            Self::Password(_) => "Password(..)",
            Self::Callback(_) => "Callback(..)",
        })
    }
}

/// One account on one service. Adapters keep durable state only in batches and
/// in [`ChatStore::private`], never by writing the shared tables.
#[async_trait]
pub trait ChatAdapter: Send + Sync + 'static {
    /// A short fixed name, such as `telegram`.
    fn service(&self) -> &'static str;

    fn sync_mode(&self) -> SyncMode;

    /// Whose account it is, as in [`AuthStep::Done`], once signed in.
    fn identity(&self) -> Result<Option<String>>;

    /// What the user is called now, where [`AuthStep::Done`] couldn't tell or it
    /// may have changed since.
    fn name(&self) -> Result<Option<String>> {
        Ok(None)
    }

    /// Whether an error from [`ChatAdapter::run`] means that the session has
    /// ended for good, and not that it is out of reach.
    fn is_signed_out(&self, _err: &anyhow::Error) -> bool {
        false
    }

    /// Whether what is in this private space goes with the session, and not with
    /// the account: signing in again replaces it.
    fn is_session(&self, space: &str) -> bool;

    /// Take the next step in signing in. A wrong code or password asks again;
    /// an error means starting over.
    async fn authenticate(&self, input: AuthInput) -> Result<AuthStep>;

    /// Receive changes until the connection fails. May be dropped at any
    /// await, so state that matters must be in the last committed batch.
    async fn run(&self, checkpoint: Option<Vec<u8>>, sink: Sink) -> Result<()>;

    /// Do one recorded job and commit a batch that finishes it. Runs while
    /// [`ChatAdapter::run`] does.
    async fn recover(&self, job: RecoveryJob, sink: Sink) -> Result<()>;

    /// Fetch about `limit` messages older than `before` and commit them,
    /// with a [`Change::GapFilled`] for the range they cover.
    async fn load_history(
        &self,
        conversation: &str,
        before: Option<i64>,
        limit: u32,
        sink: Sink,
    ) -> Result<()>;

    /// Fetch a thread, by its name, as far as it isn't here.
    async fn load_thread(&self, _conversation: &str, _thread: &str, _sink: Sink) -> Result<()> {
        Ok(())
    }

    fn offers(&self) -> Offers {
        Offers::default()
    }

    /// Do it now, or fail. Returns the conversation it is about, if there is
    /// one to show.
    async fn act(&self, _action: Action, _sink: Sink) -> Result<Option<String>> {
        bail!("Meron can't do this here yet");
    }

    /// Tell the others that this account is writing there, or has stopped. Said
    /// again every few seconds for as long as it is.
    async fn typing(&self, _conversation: &str, _active: bool) -> Result<()> {
        Ok(())
    }

    /// Who is in a conversation, and whether that is everybody or only those
    /// that `typed` may mean. `many` asks for as many as one can get at once,
    /// not for a few to mention.
    async fn members(
        &self,
        _conversation: &str,
        _typed: &str,
        _many: bool,
        _sink: Sink,
    ) -> Result<(Vec<Member>, bool)> {
        bail!("nobody knows who is in it");
    }

    /// Windows look again on [`super::store::ChatEvent::Status`].
    fn trust(&self) -> Trust {
        Trust::None
    }

    /// Whether entering a recovery key would open older messages. Told as
    /// changes of trust are.
    fn is_locked(&self) -> bool {
        false
    }

    async fn verify(&self, _input: VerifyInput, _sink: Sink) -> Result<VerifyStep> {
        bail!("there is nothing to verify here");
    }

    /// Whether it can fetch attachments: see [`ChatAdapter::download`].
    fn can_download(&self) -> bool {
        false
    }

    /// Fetch a file of a message into `to`.
    async fn download(
        &self,
        _conversation: &str,
        _message: &RemoteRef,
        _media: &Media,
        _to: &Path,
    ) -> Result<()> {
        bail!("Meron can't get attachments from here yet");
    }

    /// The picture this account has there, if it isn't the one called `known`.
    async fn picture(&self, _known: &str) -> Result<Picture> {
        Ok(Picture::Same)
    }

    /// The picture of a person or conversation, if it isn't the one called
    /// `known`: the one called `source`, or without that whichever it has.
    async fn picture_of(
        &self,
        _name: &str,
        _source: Option<&str>,
        _known: &str,
    ) -> Result<Picture> {
        Ok(Picture::Without)
    }

    /// Whether [`ChatAdapter::preview`] can tell more than came with a message.
    fn looks_up_links(&self) -> bool {
        false
    }

    /// What a link in a message leads to, if that can be told. An error is to
    /// ask again later.
    async fn preview(
        &self,
        _conversation: &str,
        _message: &RemoteRef,
        _url: &str,
    ) -> Result<Option<LinkPreview>> {
        Ok(None)
    }

    /// Fix the identity `command` will be sent under. Sends nothing.
    fn prepare(&self, txn: &str, command: Command) -> Result<Prepared>;

    /// Send it. An error counts as [`Outcome::Uncertain`].
    async fn execute(&self, prepared: &Prepared) -> Result<Outcome>;

    /// Find out what became of an earlier try, for
    /// [`Delivery::Reconcilable`] commands. [`Outcome::RetryAfter`] means it
    /// did not arrive.
    async fn reconcile(&self, _prepared: &Prepared) -> Result<Outcome> {
        Ok(Outcome::Uncertain)
    }

    /// End the session on the service.
    async fn sign_out(&self) -> Result<()>;
}
