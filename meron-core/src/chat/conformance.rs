//! What every adapter has to get right, whatever its service. A
//! [`TestService`] stands in for the service; the scenarios break the account
//! while it syncs and sends, and then compare it with the service.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use super::adapter::*;
use super::fake::{FakeAdapter, FakeServer};
use super::model::*;
use super::runtime::{AccountRuntime, now_ms};
use super::store::{ChatStore, OutboxState};
use super::telegram::test_server::Server as TelegramServer;
use crate::test_support::TempDir;

pub(super) const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

pub(super) type Contents = BTreeMap<String, Vec<(i64, String)>>;

#[derive(Clone, Copy)]
pub(super) enum SendFault {
    LostSend,
    LostAnswer,
    Refused,
}

/// A service under test's control. Dropping its adapters must lose nothing.
pub(super) trait TestService: Send + Sync {
    /// Sign in, so that syncing begins with what happens from here on.
    fn sign_in(&self, _store: &ChatStore) {}
    fn adapter(&self, store: &Arc<ChatStore>) -> Arc<dyn ChatAdapter>;
    /// What the service calls its conversation "room" or "lobby".
    fn conversation(&self, name: &'static str) -> &'static str {
        name
    }
    /// Someone else writes in the conversation the service calls that.
    fn say(&self, conversation: &str, text: &str) -> RemoteRef;
    fn edit(&self, target: &RemoteRef, text: &str);
    fn delete(&self, target: &RemoteRef);
    /// Make every update so far impossible to replay.
    fn forget_updates(&self);
    fn fail_next_send(&self, fault: SendFault);
    fn contents(&self) -> Contents;
}

impl TestService for Arc<FakeServer> {
    fn adapter(&self, _store: &Arc<ChatStore>) -> Arc<dyn ChatAdapter> {
        Arc::new(FakeAdapter {
            server: self.clone(),
        })
    }

    fn say(&self, conversation: &str, text: &str) -> RemoteRef {
        FakeServer::say(self, conversation, text)
    }

    fn edit(&self, target: &RemoteRef, text: &str) {
        self.push(Change::Edited {
            target: target.clone(),
            revision: now_ms(),
            content: Content::text(text),
        });
    }

    fn delete(&self, target: &RemoteRef) {
        self.push(Change::Deleted(vec![target.clone()]));
    }

    fn forget_updates(&self) {
        FakeServer::forget_updates(self);
    }

    fn fail_next_send(&self, fault: SendFault) {
        match fault {
            SendFault::LostSend => &self.lose_send,
            SendFault::LostAnswer => &self.lose_answer,
            SendFault::Refused => &self.refuse,
        }
        .store(true, Ordering::SeqCst);
    }

    fn contents(&self) -> Contents {
        FakeServer::contents(self)
    }
}

pub(super) struct Account {
    pub dir: TempDir,
}

impl Account {
    pub(super) fn new() -> Self {
        Self {
            dir: TempDir::new("chat"),
        }
    }

    pub(super) fn open(&self) -> Arc<ChatStore> {
        Arc::new(ChatStore::open(&self.dir.join("chat.db"), KEY).unwrap())
    }
}

pub(super) fn stored(store: &ChatStore) -> Contents {
    store
        .conversations(false)
        .unwrap()
        .into_iter()
        .map(|conversation| {
            let mut messages: Vec<_> = store
                .timeline(conversation.id, None, u32::MAX)
                .unwrap()
                .into_iter()
                .map(|message| (message.position, message.content.text))
                .collect();
            messages.reverse();
            (conversation.remote_id, messages)
        })
        .collect()
}

pub(super) async fn eventually(what: &str, check: impl Fn() -> bool) {
    for _ in 0..1000 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never happened: {what}");
}

pub(super) async fn same_as_service(store: &ChatStore, service: &dyn TestService) {
    let done = || stored(store) == service.contents() && store.outbox().unwrap().is_empty();
    for _ in 0..1000 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(stored(store), service.contents());
    panic!("still in the outbox: {:?}", store.outbox().unwrap());
}

pub(super) fn send(store: &ChatStore, conversation: &str, text: &str) -> i64 {
    store
        .enqueue(
            Command::Send {
                conversation: conversation.into(),
                content: Content::text(text),
                reply_to: None,
                thread: None,
            },
            now_ms(),
        )
        .unwrap()
        .unwrap()
}

/// Stop the account after each step of storing each batch in turn, starting
/// it again every time.
async fn survives_failing_at_every_step(service: &dyn TestService) {
    let room = service.conversation("room");
    let lobby = service.conversation("lobby");
    let account = Account::new();
    service.sign_in(&account.open());
    let first = service.say(room, "one");
    let second = service.say(room, "two");
    service.edit(&first, "one, corrected");
    service.say(lobby, "hello");
    service.delete(&second);
    service.say(room, "three");

    let mut failures = 0;
    for steps in 0.. {
        let store = account.open();
        store.fail_after.store(steps, Ordering::SeqCst);
        let generation = store.begin_run().unwrap();
        let sink = Sink {
            store: store.clone(),
            generation,
        };
        let adapter = service.adapter(&store);
        let run = adapter.run(store.checkpoint().unwrap(), sink);
        // It either fails or, having nothing left to do, waits.
        match tokio::time::timeout(Duration::from_secs(1), run).await {
            Ok(result) => {
                result.unwrap_err();
                failures += 1;
            }
            Err(_) => break,
        }
    }
    assert!(failures > 5, "only failed {failures} times");
    assert_eq!(stored(&account.open()), service.contents());
}

async fn follows_live_changes(service: &dyn TestService) {
    let room = service.conversation("room");
    let account = Account::new();
    let store = account.open();
    service.sign_in(&store);
    let runtime = AccountRuntime::start(store.clone(), service.adapter(&store))
        .await
        .unwrap();
    let target = service.say(room, "one");
    same_as_service(&store, service).await;
    service.edit(&target, "uno");
    service.say(room, "two");
    same_as_service(&store, service).await;
    service.delete(&target);
    same_as_service(&store, service).await;
    runtime.stop().await.unwrap();

    // What happens in between arrives on the next start.
    service.say(room, "three");
    let runtime = AccountRuntime::start(store.clone(), service.adapter(&store))
        .await
        .unwrap();
    same_as_service(&store, service).await;
    runtime.stop().await.unwrap();
}

async fn refetches_what_cannot_be_replayed(service: &dyn TestService) {
    let room = service.conversation("room");
    let account = Account::new();
    let store = account.open();
    for i in 0..10 {
        service.say(room, &format!("message {i}"));
    }
    service.forget_updates();
    service.say(room, "after");
    service.sign_in(&store);
    let runtime = AccountRuntime::start(store.clone(), service.adapter(&store))
        .await
        .unwrap();
    load_everything(&runtime, &store, service).await;
    runtime.stop().await.unwrap();

    // The same once there is something to go on from.
    for i in 0..10 {
        service.say(room, &format!("later {i}"));
    }
    service.forget_updates();
    service.say(room, "last");
    let runtime = AccountRuntime::start(store.clone(), service.adapter(&store))
        .await
        .unwrap();
    load_everything(&runtime, &store, service).await;
    runtime.stop().await.unwrap();
}

/// Scroll through each conversation until nothing is known to be missing, and
/// then nothing may be.
pub(super) async fn load_everything(
    runtime: &AccountRuntime,
    store: &ChatStore,
    service: &dyn TestService,
) {
    for _ in 0..1000 {
        let mut complete = store.next_job(i64::MAX).unwrap().is_none();
        for conversation in store.conversations(false).unwrap() {
            if let Some((_, before)) = store.gaps(conversation.id).unwrap().pop() {
                complete = false;
                let before = (before < i64::MAX).then_some(before);
                let _ = runtime
                    .load_history(&conversation.remote_id, before, 4)
                    .await;
            }
        }
        if complete && stored(store) == service.contents() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(stored(store), service.contents());
    panic!("something is still said to be missing");
}

/// However a send goes wrong on the way, it arrives once.
async fn sends_exactly_once(service: &dyn TestService) {
    let room = service.conversation("room");
    service.say(room, "hi");
    let account = Account::new();
    let store = account.open();
    service.sign_in(&store);
    let runtime = AccountRuntime::start(store.clone(), service.adapter(&store))
        .await
        .unwrap();
    same_as_service(&store, service).await;
    send(&store, room, "plain");
    same_as_service(&store, service).await;
    service.fail_next_send(SendFault::LostSend);
    send(&store, room, "lost on the way");
    same_as_service(&store, service).await;
    service.fail_next_send(SendFault::LostAnswer);
    let kept = send(&store, room, "answer lost");
    // Sent right after, but not to arrive before it.
    send(&store, room, "last");
    same_as_service(&store, service).await;

    let texts: Vec<_> = service.contents()[room]
        .iter()
        .map(|(_, text)| text.clone())
        .collect();
    assert_eq!(
        texts,
        ["hi", "plain", "lost on the way", "answer lost", "last"]
    );
    // The message is still the one the user saw appear.
    let id = store.conversations(false).unwrap()[0].id;
    let messages = store.timeline(id, None, 10).unwrap();
    assert!(
        messages
            .iter()
            .any(|message| message.id == kept && message.content.text == "answer lost")
    );
    assert!(messages.iter().all(|m| m.state == MessageState::Ok));
    runtime.stop().await.unwrap();
}

async fn a_refused_send_waits_for_the_user(service: &dyn TestService) {
    let room = service.conversation("room");
    service.say(room, "hi");
    let account = Account::new();
    let store = account.open();
    service.sign_in(&store);
    let runtime = AccountRuntime::start(store.clone(), service.adapter(&store))
        .await
        .unwrap();
    same_as_service(&store, service).await;
    service.fail_next_send(SendFault::Refused);
    let refused = send(&store, room, "refused");
    eventually("the send fails", || {
        store.outbox().unwrap().first().map(|entry| entry.state) == Some(OutboxState::Failed)
    })
    .await;
    // Later messages don't wait for it.
    send(&store, room, "next");
    eventually("the next one arrives", || {
        service.contents()[room].len() == 2
    })
    .await;
    store.resend(refused).unwrap();
    same_as_service(&store, service).await;
    runtime.stop().await.unwrap();
}

macro_rules! conformance {
    ($module:ident, $service:expr) => {
        mod $module {
            #[allow(unused_imports)]
            use super::*;

            conformance!(@tests $service,
                survives_failing_at_every_step,
                follows_live_changes,
                refetches_what_cannot_be_replayed,
                sends_exactly_once,
                a_refused_send_waits_for_the_user);
        }
    };
    // For services that keep no history: what they can't replay is gone.
    ($module:ident, $service:expr, no_history) => {
        mod $module {
            #[allow(unused_imports)]
            use super::*;

            conformance!(@tests $service,
                survives_failing_at_every_step,
                follows_live_changes,
                sends_exactly_once,
                a_refused_send_waits_for_the_user);
        }
    };
    (@tests $service:expr, $($name:ident),+) => {$(
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn $name() {
            super::$name(&$service).await;
        }
    )+};
}

conformance!(fake, FakeServer::new());
conformance!(fake_reconcilable, {
    let server = FakeServer::new();
    *server.delivery.lock().unwrap() = Delivery::Reconcilable;
    server
});
conformance!(telegram_private, TelegramServer::new("u"));
conformance!(telegram_group, TelegramServer::new("g"));
conformance!(telegram_channel, TelegramServer::new("c"));
conformance!(
    signal_direct,
    super::super::signal::test_server::Server::new(false),
    no_history
);
conformance!(
    signal_group,
    super::super::signal::test_server::Server::new(true),
    no_history
);
conformance!(
    matrix,
    super::super::matrix::test_server::Server::new(false)
);
conformance!(
    matrix_encrypted,
    super::super::matrix::test_server::Server::new(true)
);
conformance!(fake_answering_late, {
    let server = FakeServer::new();
    server.answer_late.store(true, Ordering::SeqCst);
    server
});

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_nobody_can_check_is_never_repeated() {
    let server = FakeServer::new();
    *server.delivery.lock().unwrap() = Delivery::BestEffort;
    server.say("room", "hi");
    let account = Account::new();
    let store = account.open();
    let runtime = AccountRuntime::start(store.clone(), server.adapter(&store))
        .await
        .unwrap();
    same_as_service(&store, &server).await;
    server.fail_next_send(SendFault::LostSend);
    let message = send(&store, "room", "maybe");
    eventually("the send is uncertain", || {
        store.outbox().unwrap()[0].state == OutboxState::Uncertain
    })
    .await;
    assert_eq!(TestService::contents(&server)["room"].len(), 1);
    store.discard(message).unwrap();
    same_as_service(&store, &server).await;
    runtime.stop().await.unwrap();
}

/// A crash between marking a send and hearing back, for each promise.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_interrupted_by_a_crash_is_settled_on_the_next_start() {
    for (delivery, arrived) in [
        (Delivery::Deduplicated, true),
        (Delivery::Deduplicated, false),
        (Delivery::Reconcilable, true),
        (Delivery::Reconcilable, false),
    ] {
        let server = FakeServer::new();
        *server.delivery.lock().unwrap() = delivery;
        server.say("room", "hi");
        let account = Account::new();
        {
            let store = account.open();
            let runtime = AccountRuntime::start(store.clone(), server.adapter(&store))
                .await
                .unwrap();
            same_as_service(&store, &server).await;
            runtime.stop().await.unwrap();
            send(&store, "room", "once");
            let entry = store.next_send(now_ms()).unwrap().unwrap();
            let adapter = server.adapter(&store);
            let prepared = adapter.prepare(&entry.txn, entry.command).unwrap();
            store.mark_sending(entry.id, &prepared).unwrap();
            if arrived {
                adapter.execute(&prepared).await.unwrap();
            }
        }
        let store = account.open();
        let runtime = AccountRuntime::start(store.clone(), server.adapter(&store))
            .await
            .unwrap();
        same_as_service(&store, &server).await;
        assert_eq!(TestService::contents(&server)["room"].len(), 2);
        runtime.stop().await.unwrap();
    }
}

/// As on a full disk: what the service answered is kept until it can be.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_whose_end_cannot_be_stored_does_not_block_the_next() {
    let server = FakeServer::new();
    server.say("room", "hi");
    let account = Account::new();
    let store = account.open();
    let runtime = AccountRuntime::start(store.clone(), server.adapter(&store))
        .await
        .unwrap();
    same_as_service(&store, &server).await;
    // The answer alone settles these.
    server.refuse.store(true, Ordering::SeqCst);
    store.fail_after.store(0, Ordering::SeqCst);
    let refused = send(&store, "room", "refused");
    eventually("the send is answered", || {
        !server.refuse.load(Ordering::SeqCst)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(store.outbox().unwrap()[0].state, OutboxState::Sending);
    store.fail_after.store(i64::MAX, Ordering::SeqCst);
    send(&store, "room", "next");
    eventually("the next one arrives", || {
        TestService::contents(&server)["room"].len() == 2
    })
    .await;
    store.discard(refused).unwrap();
    same_as_service(&store, &server).await;
    runtime.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopped_run_can_no_longer_commit() {
    let server = FakeServer::new();
    let account = Account::new();
    let store = account.open();
    let old = Sink {
        store: store.clone(),
        generation: store.begin_run().unwrap(),
    };
    let runtime = AccountRuntime::start(store.clone(), server.adapter(&store))
        .await
        .unwrap();
    let batch = ChangeBatch::new(vec![Change::Actor(ActorPatch::new("late"))]);
    assert!(old.commit(batch).await.is_err());
    runtime.stop().await.unwrap();
}

#[tokio::test]
async fn history_loads_a_page_at_a_time() {
    let server = FakeServer::new();
    for i in 1..=5 {
        server.say("room", &format!("{i}"));
    }
    server.forget_updates();
    let account = Account::new();
    let store = account.open();
    let sink = Sink {
        store: store.clone(),
        generation: store.begin_run().unwrap(),
    };
    sink.commit(ChangeBatch::new(vec![Change::Gap {
        conversation: "room".into(),
        after: None,
        before: None,
    }]))
    .await
    .unwrap();
    let room = store.conversations(false).unwrap()[0].id;
    let adapter = server.adapter(&store);
    let load = |before| adapter.load_history("room", before, 2, sink.clone());
    load(None).await.unwrap();
    assert_eq!(store.gaps(room).unwrap(), [(i64::MIN, 4)]);
    load(Some(4)).await.unwrap();
    assert_eq!(store.gaps(room).unwrap(), [(i64::MIN, 2)]);
    load(Some(2)).await.unwrap();
    assert_eq!(store.gaps(room).unwrap(), []);
    assert_eq!(stored(&store), FakeServer::contents(&server));
}

#[tokio::test]
async fn signing_in_asks_until_the_answer_is_right() {
    let account = Account::new();
    let adapter = FakeServer::new().adapter(&account.open());
    let step = adapter.authenticate(AuthInput::Start).await.unwrap();
    assert!(matches!(step, AuthStep::Password { .. }));
    let wrong = AuthInput::Password("guess".into());
    assert!(!format!("{wrong:?}").contains("guess"));
    let step = adapter.authenticate(wrong).await.unwrap();
    assert!(matches!(step, AuthStep::Password { .. }));
    let right = AuthInput::Password("secret".into());
    let step = adapter.authenticate(right).await.unwrap();
    assert!(matches!(step, AuthStep::Done { .. }));
}

/// The real thing: another process commits batches until it is killed, with no
/// chance to clean up. Every batch adds a message and moves the checkpoint, so
/// the two must agree in whatever is left.
#[cfg(unix)]
#[test]
fn killing_the_process_leaves_messages_and_checkpoint_agreeing() {
    const CHILD: &str = "MERON_CHAT_KILL_TEST";
    if let Some(dir) = std::env::var_os(CHILD) {
        let path = std::path::Path::new(&dir).join("chat.db");
        let store = ChatStore::open(&path, KEY).unwrap();
        let generation = store.begin_run().unwrap();
        let mut i: i64 = store.checkpoint().unwrap().map_or(0, |saved| {
            String::from_utf8(saved).unwrap().parse().unwrap()
        });
        loop {
            i += 1;
            let message = RemoteMessage {
                refs: vec![RemoteRef::new("", i.to_string())],
                ..RemoteMessage::new("room", i, i, Content::text(format!("message {i}")))
            };
            store
                .commit(
                    generation,
                    ChangeBatch::new(vec![Change::Message(message)]).checkpoint(i.to_string()),
                )
                .unwrap();
        }
    }
    let account = Account::new();
    let mut last = 0;
    for round in 0..8 {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "chat::conformance::killing_the_process_leaves_messages_and_checkpoint_agreeing",
            ])
            .env(CHILD, &*account.dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(300 + 37 * round));
        assert!(child.try_wait().unwrap().is_none(), "the child gave up");
        child.kill().unwrap();
        child.wait().unwrap();

        let store = account.open();
        let saved = store.checkpoint().unwrap().map_or(0, |saved| {
            String::from_utf8(saved).unwrap().parse().unwrap()
        });
        let messages = stored(&store).remove("room").unwrap_or_default();
        assert_eq!(messages.len() as i64, saved);
        assert_eq!(messages.last().map_or(0, |(position, _)| *position), saved);
        assert!(saved >= last);
        last = saved;
    }
    assert!(last > 0, "the child never stored anything");
}
