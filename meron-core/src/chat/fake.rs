//! A chat service in memory, and an adapter for it. The server outlives the
//! adapters that talk to it, and fails on request, so tests can break an
//! account at any point and see whether it still ends up like the server.

use anyhow::{Result, bail};
use async_trait::async_trait;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

use super::adapter::*;
use super::model::*;

#[derive(Default)]
struct State {
    /// Everything that ever happened, numbered from 1.
    log: Vec<Change>,
    /// Updates up to this number can't be replayed any more.
    forgotten: usize,
    history: BTreeMap<String, BTreeMap<i64, RemoteMessage>>,
    /// What a transaction was answered with.
    answers: HashMap<String, Receipt>,
}

pub(super) struct FakeServer {
    state: Mutex<State>,
    /// Held while something is given a position and logged under it.
    posting: Mutex<()>,
    changed: Notify,
    pub(super) delivery: Mutex<Delivery>,
    /// Updates per batch.
    pub(super) batch: AtomicUsize,
    /// Take the next send, but lose the answer.
    pub(super) lose_answer: AtomicBool,
    /// Lose the next send before it arrives.
    pub(super) lose_send: AtomicBool,
    /// Refuse the next send.
    pub(super) refuse: AtomicBool,
    /// Answer sends with "accepted" and leave the rest to syncing.
    pub(super) answer_late: AtomicBool,
    /// Held up: signing in and fetching history, by whoever locks this.
    pub(super) slow: tokio::sync::Mutex<()>,
    /// How many are held up.
    pub(super) held_up: AtomicUsize,
    pub(super) signed_out: AtomicUsize,
    /// How many files were fetched.
    pub(super) fetched: AtomicUsize,
    /// Holds up the answer to signing out.
    pub(super) slow_sign_out: tokio::sync::Mutex<()>,
    pub(super) refuse_sign_out: AtomicBool,
    /// The session was ended from elsewhere.
    pub(super) ended: AtomicBool,
    /// What the user is called since signing in.
    pub(super) called: Mutex<Option<String>>,
    /// The account's picture, and what it is called.
    pub(super) picture: Mutex<Option<(String, Vec<u8>)>>,
    /// Those of others, by whose they are.
    pub(super) faces: Mutex<HashMap<String, (String, Vec<u8>)>>,
    /// Said while the next picture is being fetched.
    pub(super) meanwhile: Mutex<Option<Change>>,
    /// What links lead to.
    pub(super) pages: Mutex<HashMap<String, LinkPreview>>,
    /// Whose picture and which link was asked for.
    pub(super) asked: Mutex<Vec<String>>,
}

impl FakeServer {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::default(),
            posting: Mutex::default(),
            changed: Notify::new(),
            delivery: Mutex::new(Delivery::Deduplicated),
            batch: AtomicUsize::new(3),
            lose_answer: AtomicBool::new(false),
            lose_send: AtomicBool::new(false),
            refuse: AtomicBool::new(false),
            answer_late: AtomicBool::new(false),
            slow: tokio::sync::Mutex::default(),
            fetched: AtomicUsize::new(0),
            held_up: AtomicUsize::new(0),
            signed_out: AtomicUsize::new(0),
            slow_sign_out: tokio::sync::Mutex::default(),
            refuse_sign_out: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            called: Mutex::default(),
            picture: Mutex::default(),
            faces: Mutex::default(),
            meanwhile: Mutex::default(),
            pages: Mutex::default(),
            asked: Mutex::default(),
        })
    }

    async fn hold_up(&self) {
        self.held_up.fetch_add(1, Ordering::SeqCst);
        drop(self.slow.lock().await);
        self.held_up.fetch_sub(1, Ordering::SeqCst);
    }

    pub(super) fn push(&self, change: Change) {
        let mut state = self.state.lock().unwrap();
        match &change {
            Change::Message(message) | Change::MessageUpdated(message) => {
                state
                    .history
                    .entry(message.conversation.clone())
                    .or_default()
                    .insert(message.position, message.clone());
            }
            Change::Deleted(refs) => {
                for messages in state.history.values_mut() {
                    messages.retain(|_, message| !message.refs.iter().any(|r| refs.contains(r)));
                }
            }
            Change::Edited {
                target,
                revision,
                content,
            } => {
                for message in state.history.values_mut().flat_map(BTreeMap::values_mut) {
                    if message.refs.contains(target) {
                        message.content = content.clone();
                        message.revision = *revision;
                    }
                }
            }
            _ => {}
        }
        state.log.push(change);
        drop(state);
        self.changed.notify_waiters();
    }

    /// Someone else writes in `conversation`, in 1970.
    pub(super) fn say(&self, conversation: &str, text: &str) -> RemoteRef {
        self.say_at(conversation, text, None)
    }

    /// Someone else writes just now.
    pub(super) fn say_now(&self, conversation: &str, text: &str) -> RemoteRef {
        let now = super::runtime::now_ms();
        self.say_at(conversation, text, Some(now))
    }

    fn say_at(&self, conversation: &str, text: &str, date: Option<i64>) -> RemoteRef {
        let _posting = self.posting.lock().unwrap();
        let position = self.next_position();
        let target = RemoteRef::new("", position.to_string());
        self.push(Change::Message(RemoteMessage {
            refs: vec![target.clone()],
            sender: Some("grace".into()),
            ..RemoteMessage::new(
                conversation,
                position,
                date.unwrap_or(position * 1000),
                Content::text(text),
            )
        }));
        target
    }

    fn next_position(&self) -> i64 {
        self.state.lock().unwrap().log.len() as i64 + 1
    }

    /// End the session, as from another device.
    pub(super) fn end_session(&self) {
        self.ended.store(true, Ordering::SeqCst);
        self.changed.notify_waiters();
    }

    /// Drop every update so far, as a service does for an account that was
    /// away too long. The messages themselves stay in the history.
    pub(super) fn forget_updates(&self) {
        let mut state = self.state.lock().unwrap();
        state.forgotten = state.log.len();
    }

    /// Position and text of each message, per conversation.
    pub(super) fn contents(&self) -> BTreeMap<String, Vec<(i64, String)>> {
        let state = self.state.lock().unwrap();
        state
            .history
            .iter()
            .map(|(conversation, messages)| {
                let messages = messages
                    .iter()
                    .map(|(position, message)| (*position, message.content.text.clone()))
                    .collect();
                (conversation.clone(), messages)
            })
            .collect()
    }

    fn receive(&self, prepared: &Prepared) -> Receipt {
        let _posting = self.posting.lock().unwrap();
        let identity = String::from_utf8(prepared.identity.clone()).unwrap();
        if let Some(receipt) = self.state.lock().unwrap().answers.get(&identity)
            && prepared.delivery == Delivery::Deduplicated
        {
            return receipt.clone();
        }
        let mut receipt = Receipt::default();
        match &prepared.command {
            Command::Send {
                conversation,
                content,
                reply_to,
                thread,
            } => {
                let position = self.next_position();
                receipt = Receipt {
                    refs: vec![RemoteRef::new("", position.to_string())],
                    position: Some(position),
                    date: Some(position * 1000),
                    ..Receipt::default()
                };
                self.push(Change::Message(RemoteMessage {
                    refs: receipt.refs.clone(),
                    txn: Some(prepared.txn.clone()),
                    outgoing: true,
                    reply_to: reply_to.clone(),
                    thread: thread.clone(),
                    ..RemoteMessage::new(conversation, position, position * 1000, content.clone())
                }));
            }
            Command::Edit {
                target, content, ..
            } => self.push(Change::Edited {
                target: target.clone(),
                revision: self.next_position(),
                content: content.clone(),
            }),
            Command::Delete { targets, .. } => self.push(Change::Deleted(targets.clone())),
            Command::React {
                target, key, added, ..
            } => self.push(Change::Reacted {
                target: target.clone(),
                actor: "me".into(),
                key: key.clone(),
                added: *added,
            }),
            Command::MarkRead {
                conversation,
                position,
            } => self.push(Change::Read {
                conversation: conversation.clone(),
                reader: None,
                position: *position,
            }),
        }
        let mut state = self.state.lock().unwrap();
        state.answers.insert(identity, receipt.clone());
        receipt
    }
}

pub(super) struct FakeAdapter {
    pub(super) server: Arc<FakeServer>,
}

fn checkpoint(seen: usize) -> Vec<u8> {
    seen.to_string().into_bytes()
}

#[async_trait]
impl ChatAdapter for FakeAdapter {
    fn service(&self) -> &'static str {
        "fake"
    }

    fn identity(&self) -> Result<Option<String>> {
        Ok(Some("me".into()))
    }

    fn name(&self) -> Result<Option<String>> {
        Ok(self.server.called.lock().unwrap().clone())
    }

    fn is_signed_out(&self, _err: &anyhow::Error) -> bool {
        self.server.ended.load(Ordering::SeqCst)
    }

    fn is_session(&self, space: &str) -> bool {
        space == "session"
    }

    fn sync_mode(&self) -> SyncMode {
        SyncMode::Checkpoint
    }

    fn offers(&self) -> Offers {
        Offers {
            mute: true,
            leave: true,
            blocks: true,
            ..Offers::default()
        }
    }

    async fn members(
        &self,
        conversation: &str,
        _typed: &str,
        _many: bool,
        _sink: Sink,
    ) -> Result<(Vec<Member>, bool)> {
        if conversation != "room" {
            bail!("nobody knows");
        }
        let member = |id: &str, name: &str| Member {
            id: id.into(),
            name: name.into(),
            ..Member::default()
        };
        let members = [
            member("me", "Ada"),
            member("bob", "Bob B"),
            member("u3", "Bo_b_"),
        ];
        Ok((members.into(), true))
    }

    async fn act(&self, action: Action, sink: Sink) -> Result<Option<String>> {
        let change = match action {
            Action::Mute {
                conversation,
                muted,
            } => Change::ConversationUpdated(ConversationPatch {
                muted_until: Some(if muted { i64::MAX } else { 0 }),
                ..ConversationPatch::new(conversation)
            }),
            Action::Leave { conversation } => Change::ConversationLeft(conversation),
            Action::WriteTo { actor } => {
                let key = format!("with-{actor}");
                let patch = ConversationPatch {
                    kind: Some(super::model::ConversationKind::Direct),
                    joined: Some(true),
                    ..ConversationPatch::new(&key)
                };
                let patch = vec![Change::Conversation(patch)];
                sink.commit(ChangeBatch::new(patch)).await?;
                return Ok(Some(key));
            }
            _ => bail!("not here"),
        };
        self.server.push(change);
        Ok(None)
    }

    async fn authenticate(&self, input: AuthInput) -> Result<AuthStep> {
        self.server.hold_up().await;
        Ok(match input {
            AuthInput::Password(password) if password == "secret" => AuthStep::Done {
                remote_id: "me".into(),
                name: "Ada".into(),
            },
            _ => AuthStep::Password {
                hint: "it's secret".into(),
                browser: false,
            },
        })
    }

    async fn run(&self, saved: Option<Vec<u8>>, sink: Sink) -> Result<()> {
        let mut seen: usize = match saved {
            Some(saved) => String::from_utf8(saved)?.parse()?,
            None => 0,
        };
        loop {
            let changed = self.server.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            if self.server.ended.load(Ordering::SeqCst) {
                bail!("the session has ended");
            }
            let batch = {
                let state = self.server.state.lock().unwrap();
                if seen < state.forgotten {
                    // Too far behind: skip ahead, and owe the difference.
                    seen = state.forgotten;
                    let mut batch = ChangeBatch::default();
                    for conversation in state.history.keys() {
                        batch.changes.push(Change::Gap {
                            conversation: conversation.clone(),
                            after: None,
                            before: None,
                        });
                        batch.jobs.push(RecoveryJob {
                            key: format!("history/{conversation}"),
                            payload: conversation.clone().into_bytes(),
                        });
                    }
                    Some(batch.checkpoint(checkpoint(seen)))
                } else if seen < state.log.len() {
                    let end = state
                        .log
                        .len()
                        .min(seen + self.server.batch.load(Ordering::SeqCst));
                    let changes = state.log[seen..end].to_vec();
                    seen = end;
                    Some(ChangeBatch::new(changes).checkpoint(checkpoint(seen)))
                } else {
                    None
                }
            };
            match batch {
                Some(batch) => sink.commit(batch).await?,
                None => changed.await,
            }
        }
    }

    async fn recover(&self, job: RecoveryJob, sink: Sink) -> Result<()> {
        let conversation = String::from_utf8(job.payload)?;
        let messages: Vec<_> = {
            let state = self.server.state.lock().unwrap();
            state.history[&conversation].values().cloned().collect()
        };
        let mut changes: Vec<_> = messages.into_iter().map(Change::Message).collect();
        changes.push(Change::GapFilled {
            conversation,
            from: None,
            to: None,
        });
        sink.commit(ChangeBatch {
            finished_jobs: vec![job.key],
            ..ChangeBatch::new(changes)
        })
        .await
    }

    async fn load_history(
        &self,
        conversation: &str,
        before: Option<i64>,
        limit: u32,
        sink: Sink,
    ) -> Result<()> {
        self.server.hold_up().await;
        let page: Vec<_> = {
            let state = self.server.state.lock().unwrap();
            state.history[conversation]
                .range(..before.unwrap_or(i64::MAX))
                .rev()
                .take(limit as usize)
                .map(|(_, message)| message.clone())
                .collect()
        };
        // A short page reached the start.
        let from = (page.len() == limit as usize).then(|| page[page.len() - 1].position);
        let mut changes: Vec<_> = page.into_iter().map(Change::Message).collect();
        changes.push(Change::GapFilled {
            conversation: conversation.into(),
            from,
            to: before.map(|before| before - 1),
        });
        sink.commit(ChangeBatch::new(changes)).await
    }

    fn prepare(&self, txn: &str, command: Command) -> Result<Prepared> {
        Ok(Prepared {
            txn: txn.into(),
            command,
            delivery: *self.server.delivery.lock().unwrap(),
            identity: format!("id-{txn}").into_bytes(),
        })
    }

    async fn picture(&self, known: &str) -> Result<Picture> {
        Ok(match self.server.picture.lock().unwrap().clone() {
            None => Picture::Without,
            Some((id, _)) if id == known => Picture::Same,
            Some((id, image)) => Picture::New { id, image },
        })
    }

    async fn picture_of(&self, name: &str, _source: Option<&str>, known: &str) -> Result<Picture> {
        self.server.asked.lock().unwrap().push(name.into());
        let meanwhile = self.server.meanwhile.lock().unwrap().take();
        if let Some(change) = meanwhile {
            self.server.push(change);
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            return Ok(Picture::Same);
        }
        Ok(match self.server.faces.lock().unwrap().get(name).cloned() {
            None => Picture::Without,
            Some((id, _)) if id == known => Picture::Same,
            Some((id, image)) => Picture::New { id, image },
        })
    }

    fn looks_up_links(&self) -> bool {
        true
    }

    async fn preview(
        &self,
        _conversation: &str,
        _message: &RemoteRef,
        url: &str,
    ) -> Result<Option<LinkPreview>> {
        self.server.asked.lock().unwrap().push(url.into());
        Ok(self.server.pages.lock().unwrap().get(url).cloned())
    }

    fn can_download(&self) -> bool {
        true
    }

    async fn download(
        &self,
        _conversation: &str,
        _message: &RemoteRef,
        media: &Media,
        to: &std::path::Path,
    ) -> Result<()> {
        self.server.fetched.fetch_add(1, Ordering::SeqCst);
        // Long enough to be asked for again meanwhile.
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        std::fs::write(to, &media.source)?;
        Ok(())
    }

    async fn execute(&self, prepared: &Prepared) -> Result<Outcome> {
        if self.server.refuse.swap(false, Ordering::SeqCst) {
            return Ok(Outcome::Rejected("not allowed".into()));
        }
        if self.server.lose_send.swap(false, Ordering::SeqCst) {
            bail!("connection lost before the send arrived");
        }
        let receipt = self.server.receive(prepared);
        if self.server.lose_answer.swap(false, Ordering::SeqCst) {
            bail!("connection lost before the answer arrived");
        }
        if self.server.answer_late.load(Ordering::SeqCst) {
            return Ok(Outcome::Accepted);
        }
        Ok(Outcome::Confirmed(receipt))
    }

    async fn reconcile(&self, prepared: &Prepared) -> Result<Outcome> {
        let identity = String::from_utf8(prepared.identity.clone())?;
        let state = self.server.state.lock().unwrap();
        Ok(match state.answers.get(&identity) {
            Some(receipt) => Outcome::Confirmed(receipt.clone()),
            None => Outcome::RetryAfter(0),
        })
    }

    async fn sign_out(&self) -> Result<()> {
        self.server.signed_out.fetch_add(1, Ordering::SeqCst);
        drop(self.server.slow_sign_out.lock().await);
        if self.server.refuse_sign_out.load(Ordering::SeqCst) {
            bail!("no way to say so");
        }
        Ok(())
    }
}
