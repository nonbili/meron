use libsignal_service::content::{
    ContentBody, DataMessage, DataMessageFlags, DecryptionErrorMessage, EditMessage,
    GroupContextV2, Reaction, ReceiptMessage, SyncMessage, TypingMessage, sync_message,
};
use libsignal_service::proto::attachment_pointer::{
    AttachmentIdentifier, Flags as AttachmentPointerFlags,
};
use libsignal_service::proto::content::Content as Proto;
use libsignal_service::proto::data_message::{AdminDelete, Delete, PollCreate};
use libsignal_service::proto::{
    AccountRecord, ContactRecord, GroupV2Record, Preview, StorageRecord, account_record,
    storage_record, sync_message as sync,
};
use libsignal_service::proto::{BodyRange, body_range, receipt_message, typing_message};
use libsignal_service::protocol::{
    DeviceId, Direction, IdentityKeyPair, IdentityKeyStore, ProtocolAddress,
};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::account::{ACCEPTED, ACCOUNT, ASKED, BLOCKED, SENT, UPLOADED};
use super::convert::{message_ref, next_position, to_signal};
use super::keys::{Identity, Keys, Own};
use super::test_server::*;
use crate::chat::adapter::*;
use crate::chat::conformance::{
    Account, SendFault, TestService, eventually, same_as_service, send, stored,
};
use crate::chat::model::*;
use crate::chat::runtime::{AccountRuntime, now_ms};
use crate::chat::store::{
    ChatEvent, ChatStore, ConversationRow, MessageRow, OutboxState, PrivateWrite,
};

struct Fixture {
    server: Arc<Server>,
    store: Arc<ChatStore>,
    runtime: Option<AccountRuntime>,
    account: Account,
}

async fn fixture() -> Fixture {
    fixture_on(Server::new(false)).await
}

async fn fixture_on(server: Arc<Server>) -> Fixture {
    let account = Account::new();
    let store = account.open();
    server.sign_in(&store);
    let mut fixture = Fixture {
        server,
        store,
        runtime: None,
        account,
    };
    fixture.start().await;
    fixture
}

impl Fixture {
    async fn start(&mut self) {
        let adapter = Arc::new(self.server.signal_adapter(&self.store));
        self.runtime = Some(
            AccountRuntime::start(self.store.clone(), adapter)
                .await
                .unwrap(),
        );
    }

    async fn stop(&mut self) {
        self.runtime.take().unwrap().stop().await.unwrap();
    }

    /// Wait until everything sent to Meron has been received.
    async fn settled(&self) {
        eventually("everything is received", || self.server.waiting() == 0).await;
    }

    async fn sent(&self) {
        eventually("everything is sent", || {
            self.store.outbox().unwrap().is_empty()
        })
        .await;
    }

    /// Wait until nothing is being sent, received or looked up, which typing
    /// gives way to.
    async fn idle(&self) {
        eventually("nothing is going on", || {
            self.server.waiting() == 0
                && self.store.outbox().unwrap().is_empty()
                && self.store.next_job(now_ms()).unwrap().is_none()
                && self.store.private_turn.try_lock().is_ok()
        })
        .await;
    }

    fn chat(&self, conversation: &str) -> Option<ConversationRow> {
        let mut all = self.store.conversations(false).unwrap();
        all.extend(self.store.conversations(true).unwrap());
        all.into_iter().find(|row| row.remote_id == conversation)
    }

    fn messages(&self, conversation: &str) -> Vec<MessageRow> {
        let Some(chat) = self.chat(conversation) else {
            return Vec::new();
        };
        let mut messages = self.store.timeline(chat.id, None, 100).unwrap();
        messages.reverse();
        messages
    }

    fn texts(&self, conversation: &str) -> Vec<String> {
        let messages = self.messages(conversation).into_iter();
        messages.map(|message| message.content.text).collect()
    }

    fn enqueue(&self, command: Command) {
        self.store.enqueue(command, now_ms()).unwrap();
    }

    fn say(&self, from: &str, text: &str) -> u64 {
        self.server.deliver(from, self.server.text(false, text))
    }

    /// Something this account's phone tells its other devices.
    fn phone_tells(&self, content: sync_message::Content) {
        self.server.deliver(
            ME,
            SyncMessage {
                content: Some(content),
                ..SyncMessage::default()
            },
        );
    }
}

fn reaction(author: &str, sent: u64, emoji: &str, remove: bool) -> DataMessage {
    DataMessage {
        reaction: Some(Reaction {
            emoji: Some(emoji.into()),
            remove: Some(remove),
            target_author_aci: Some(author.into()),
            target_sent_timestamp: Some(sent),
            ..Reaction::default()
        }),
        ..DataMessage::default()
    }
}

fn keys_of(row: &MessageRow) -> Vec<&str> {
    row.reactions.iter().map(|total| &*total.key).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_whose_receipt_got_lost_is_stored_once() {
    let mut f = fixture().await;
    f.server.state().lose_acks = 2;
    f.say(ALICE, "one");
    f.say(ALICE, "two");
    eventually("both are stored", || f.texts(ALICE).len() == 2).await;
    let lost = || f.server.state().lose_acks == 0;
    eventually("both receipts are lost", lost).await;
    assert_eq!(f.server.waiting(), 2);
    f.stop().await;
    f.start().await;
    f.settled().await;
    f.say(ALICE, "three");
    f.settled().await;
    assert_eq!(f.texts(ALICE), ["one", "two", "three"]);
    assert_eq!(f.chat(ALICE).unwrap().unread, 3);
}

/// The keys to the next message live in the store alone: a run that fails to
/// store one must not have used them up.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_could_not_be_stored_can_still_be_read_later() {
    let mut f = fixture().await;
    f.say(ALICE, "one");
    f.settled().await;
    f.store.fail_after.store(0, Ordering::SeqCst);
    f.say(ALICE, "two");
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(f.server.waiting(), 1);
    f.stop().await;
    f.store.fail_after.store(i64::MAX, Ordering::SeqCst);
    f.start().await;
    f.settled().await;
    assert_eq!(f.texts(ALICE), ["one", "two"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_phone_does_shows_here() {
    let f = fixture().await;
    let first = f.say(ALICE, "one");
    f.say(ALICE, "two");
    f.settled().await;
    let sent = |text: &str, at: u64| {
        sync_message::Content::Sent(sync::Sent {
            destination_service_id: Some(ALICE.into()),
            timestamp: Some(at),
            message: Some(f.server.text(false, text)),
            ..sync::Sent::default()
        })
    };
    let at = now_ms() as u64;
    f.phone_tells(sent("from my phone", at));
    f.settled().await;
    let last = f.messages(ALICE).pop().unwrap();
    assert!(last.outgoing);
    assert_eq!(last.content.text, "from my phone");
    assert_eq!(f.chat(ALICE).unwrap().unread, 2);

    f.server.deliver(
        ME,
        SyncMessage {
            read: vec![sync::Read {
                sender_aci: Some(ALICE.into()),
                timestamp: Some(first),
                ..sync::Read::default()
            }],
            ..SyncMessage::default()
        },
    );
    f.settled().await;
    assert_eq!(f.chat(ALICE).unwrap().unread, 1);

    f.phone_tells(sync_message::Content::Sent(sync::Sent {
        destination_service_id: Some(ALICE.into()),
        timestamp: Some(at + 1),
        edit_message: Some(EditMessage {
            target_sent_timestamp: Some(at),
            data_message: Some(f.server.text(false, "from my phone, edited")),
        }),
        ..sync::Sent::default()
    }));
    f.settled().await;
    let last = f.messages(ALICE).pop().unwrap();
    assert!(last.edited);
    assert_eq!(last.content.text, "from my phone, edited");

    let address = |author: &str, sent: u64| libsignal_service::proto::AddressableMessage {
        author: Some(
            libsignal_service::proto::addressable_message::Author::AuthorServiceId(author.into()),
        ),
        sent_timestamp: Some(sent),
    };
    let alice = || {
        Some(libsignal_service::proto::ConversationIdentifier {
            identifier: Some(
                libsignal_service::proto::conversation_identifier::Identifier::ThreadServiceId(
                    ALICE.into(),
                ),
            ),
        })
    };
    f.phone_tells(sync_message::Content::DeleteForMe(sync::DeleteForMe {
        message_deletes: vec![sync::delete_for_me::MessageDeletes {
            conversation: alice(),
            messages: vec![address(ALICE, first)],
        }],
        ..sync::DeleteForMe::default()
    }));
    f.settled().await;
    assert_eq!(f.texts(ALICE), ["two", "from my phone, edited"]);

    // Deleting the conversation there leaves what it hadn't seen.
    f.say(ALICE, "since then");
    f.phone_tells(sync_message::Content::DeleteForMe(sync::DeleteForMe {
        conversation_deletes: vec![sync::delete_for_me::ConversationDelete {
            conversation: alice(),
            most_recent_messages: vec![address(ME, at)],
            ..sync::delete_for_me::ConversationDelete::default()
        }],
        ..sync::DeleteForMe::default()
    }));
    f.settled().await;
    assert_eq!(f.texts(ALICE), ["since then"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reaction_replaces_the_one_before_and_starts_no_conversation() {
    let f = fixture().await;
    let sent = f.say(ALICE, "one");
    f.settled().await;
    f.server.deliver(ALICE, reaction(ALICE, sent, "👍", false));
    f.server.deliver(ALICE, reaction(ALICE, sent, "❤️", false));
    f.settled().await;
    assert_eq!(keys_of(&f.messages(ALICE)[0]), ["❤️"]);
    f.server.deliver(ALICE, reaction(ALICE, sent, "❤️", true));
    // Somebody who isn't in the conversation has no say in it.
    f.server.deliver(EVE, reaction(ALICE, sent, "😈", false));
    f.settled().await;
    assert!(keys_of(&f.messages(ALICE)[0]).is_empty());
    assert!(f.chat(EVE).is_none());

    f.enqueue(Command::React {
        conversation: ALICE.into(),
        target: message_ref(ALICE, sent),
        key: "🎉".into(),
        added: true,
    });
    f.sent().await;
    let row = &f.messages(ALICE)[0];
    assert_eq!(keys_of(row), ["🎉"]);
    let (_, message) = f.server.sent_to(ALICE).pop().unwrap();
    let theirs = message.reaction.unwrap();
    assert_eq!(theirs.target_author_aci(), ALICE);
    assert_eq!(theirs.target_sent_timestamp(), sent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edited_message_goes_by_both_times() {
    let f = fixture().await;
    TestService::say(&f.server, ALICE, "hi");
    f.settled().await;
    send(&f.store, ALICE, "helo");
    f.sent().await;
    let (first, _) = f.server.sent_to(ALICE)[0];
    f.enqueue(Command::Edit {
        conversation: ALICE.into(),
        target: message_ref(ME, first),
        content: Content::text("hello"),
    });
    f.sent().await;
    same_as_service(&f.store, &f.server).await;
    let edited = {
        let state = f.server.state();
        let edit = state
            .sent
            .iter()
            .find(|sent| sent.to == ALICE && matches!(sent.content, Proto::EditMessage(_)));
        edit.unwrap().sent
    };
    assert_ne!(edited, first);
    f.server.deliver(ALICE, reaction(ME, edited, "👍", false));
    f.settled().await;
    let last = f.messages(ALICE).pop().unwrap();
    assert!(last.edited);
    assert_eq!(keys_of(&last), ["👍"]);

    f.enqueue(Command::Delete {
        conversation: ALICE.into(),
        targets: vec![message_ref(ME, first)],
        for_everyone: true,
    });
    f.sent().await;
    same_as_service(&f.store, &f.server).await;
    assert_eq!(f.texts(ALICE), ["hi"]);
}

/// A message that doesn't state the timer turns it off for everybody.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disappearing_messages_stay_that_way_and_count_from_reading() {
    let f = fixture().await;
    f.server.deliver(
        ALICE,
        DataMessage {
            flags: Some(DataMessageFlags::ExpirationTimerUpdate as u32),
            expire_timer: Some(3600),
            expire_timer_version: Some(4),
            ..DataMessage::default()
        },
    );
    f.server.deliver(
        ALICE,
        DataMessage {
            expire_timer: Some(3600),
            expire_timer_version: Some(4),
            ..f.server.text(false, "gone in an hour")
        },
    );
    // Written before she knew.
    f.server.deliver(
        ALICE,
        DataMessage {
            expire_timer_version: Some(3),
            ..f.server.text(false, "stays")
        },
    );
    f.settled().await;
    let notice = f.messages(ALICE)[0].content.notice.clone().unwrap();
    assert_eq!((&*notice.kind, &*notice.detail), ("timer", "3600"));
    send(&f.store, ALICE, "mine too");
    f.sent().await;
    let (_, message) = f.server.sent_to(ALICE).pop().unwrap();
    assert_eq!(message.expire_timer, Some(3600));
    assert_eq!(message.expire_timer_version, Some(4));

    // Unread, hers has all the time in the world.
    let hours = |count: i64| now_ms() + count * 3_600_000;
    f.store.remove_expired(hours(2)).unwrap();
    assert_eq!(f.texts(ALICE), ["", "gone in an hour", "stays"]);
    f.enqueue(Command::MarkRead {
        conversation: ALICE.into(),
        position: i64::MAX - 1,
    });
    f.sent().await;
    f.store.remove_expired(hours(0)).unwrap();
    assert_eq!(f.texts(ALICE).len(), 3);
    f.store.remove_expired(hours(2)).unwrap();
    assert_eq!(f.texts(ALICE), ["", "stays"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_heard_from_blocked_people() {
    let f = fixture().await;
    f.phone_tells(sync_message::Content::Blocked(sync::Blocked {
        acis: vec![EVE.into()],
        ..sync::Blocked::default()
    }));
    f.say(EVE, "buy this");
    f.settled().await;
    assert!(f.chat(EVE).is_none());
    f.phone_tells(sync_message::Content::Blocked(sync::Blocked::default()));
    f.say(EVE, "sorry");
    f.settled().await;
    assert_eq!(f.texts(EVE), ["sorry"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_cannot_be_read_is_shown_and_the_session_repaired() {
    let f = fixture().await;
    f.say(ALICE, "one");
    f.settled().await;
    // Alice hears back, so what follows is in an established session.
    send(&f.store, ALICE, "two");
    f.sent().await;
    f.server
        .deliver_spoiled(ALICE, f.server.text(false, "garbled"));
    f.settled().await;
    let last = f.messages(ALICE).pop().unwrap();
    assert_eq!(last.state, MessageState::Undecryptable);
    eventually("Alice is told to start over", || {
        let state = f.server.state();
        let mut sent = state.sent.iter();
        sent.any(|sent| sent.to == ALICE && matches!(sent.content, Proto::NullMessage(_)))
    })
    .await;
    f.say(ALICE, "clear again");
    f.settled().await;
    assert_eq!(f.texts(ALICE), ["one", "two", "", "clear again"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_they_could_not_read_is_sent_to_them_again() {
    let f = fixture().await;
    f.say(ALICE, "hi");
    f.settled().await;
    send(&f.store, ALICE, "hello");
    f.sent().await;
    let (sent, _) = f.server.sent_to(ALICE)[0];
    let error = |timestamp| {
        ContentBody::DecryptionErrorMessage(DecryptionErrorMessage {
            ratchet_key: None,
            timestamp: Some(timestamp),
            device_id: Some(2),
        })
    };
    f.server.deliver(ALICE, error(i64::MIN as u64));
    // Eve was never sent it, and has no business asking.
    f.server.deliver(EVE, error(sent));
    f.server.deliver(ALICE, error(sent));
    eventually("it is sent again", || f.server.sent_to(ALICE).len() == 2).await;
    let again = f.server.sent_to(ALICE)[1].clone();
    assert_eq!((again.0, again.1.body()), (sent, "hello"));
    f.settled().await;
    eventually("no work is left", || {
        f.store.next_job(i64::MAX).unwrap().is_none()
    })
    .await;
    assert!(f.server.sent_to(EVE).is_empty());
    assert_eq!(f.texts(ALICE), ["hi", "hello"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn new_keys_are_accepted_and_pointed_out() {
    let f = fixture().await;
    f.say(ALICE, "one");
    f.settled().await;
    f.server.new_phone(ALICE);
    f.say(ALICE, "from my new phone");
    f.settled().await;
    let messages = f.messages(ALICE);
    assert_eq!(messages.len(), 3);
    let kinds: Vec<_> = messages
        .iter()
        .filter_map(|message| message.content.notice.as_ref())
        .map(|notice| &*notice.kind)
        .collect();
    assert_eq!(kinds, ["identity_changed"]);
    assert!(messages[1].content.notice.is_some());
    assert_eq!(f.chat(ALICE).unwrap().unread, 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn groups_listen_to_their_members_and_admins() {
    let f = fixture_on(Server::new(true)).await;
    let group = the_group();
    let first = f.server.deliver(BOB, f.server.text(true, "hi all"));
    eventually("the group is known", || {
        f.chat(&group).is_some_and(|chat| chat.title == "Book club")
    })
    .await;
    f.server.deliver(EVE, f.server.text(true, "let me in"));
    let delete = |sent| DataMessage {
        admin_delete: Some(AdminDelete {
            target_author_aci_binary: Some(id(BOB).service_id_binary()),
            target_sent_timestamp: Some(sent),
        }),
        ..f.server.text(true, "")
    };
    f.server.deliver(BOB, delete(first));
    f.settled().await;
    assert_eq!(f.texts(&group), ["hi all"]);
    f.server.deliver(ALICE, delete(first));
    f.settled().await;
    assert!(f.texts(&group).is_empty());

    // Only admins may write now, and then this account isn't even in it.
    let change = |change: &dyn Fn(&mut super::account::Group)| {
        let mut state = f.server.state();
        state.group.revision += 1;
        change(&mut state.group);
    };
    change(&|group| group.announcements = true);
    f.server.deliver(ALICE, f.server.text(true, "quiet"));
    eventually("nothing can be sent", || {
        !f.chat(&group).unwrap().capabilities.send
    })
    .await;
    change(&|group| group.members.retain(|member| member != ME));
    f.server.deliver(ALICE, f.server.text(true, "bye"));
    eventually("the account has left", || !f.chat(&group).unwrap().joined).await;
    send(&f.store, &group, "wait");
    eventually("the send is refused", || {
        f.store.outbox().unwrap().first().map(|entry| entry.state) == Some(OutboxState::Failed)
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_group_message_goes_again_only_to_those_it_did_not_reach() {
    let f = fixture_on(Server::new(true)).await;
    let group = the_group();
    f.server.deliver(ALICE, f.server.text(true, "hi all"));
    eventually("the group is known", || {
        f.chat(&group).is_some_and(|chat| chat.capabilities.send)
    })
    .await;
    f.server.state().unreachable.insert(BOB.into());
    send(&f.store, &group, "hello");
    eventually("Alice has it", || f.server.sent_to(ALICE).len() == 1).await;
    assert!(!f.store.outbox().unwrap().is_empty());
    f.server.state().unreachable.clear();
    f.sent().await;
    let (alice, bob) = (f.server.sent_to(ALICE), f.server.sent_to(BOB));
    assert_eq!((alice.len(), bob.len()), (1, 1));
    assert_eq!(alice[0].0, bob[0].0);

    // One member's trouble doesn't hold up everybody for good.
    f.server.state().unreachable.insert(BOB.into());
    send(&f.store, &group, "never mind Bob");
    f.sent().await;
    assert_eq!(f.server.sent_to(ALICE).len(), 2);
    assert_eq!(f.texts(&group), ["hi all", "hello", "never mind Bob"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn strangers_are_not_told_what_was_read() {
    let f = fixture().await;
    let sent = f.say(ALICE, "hi");
    f.settled().await;
    let read = || Command::MarkRead {
        conversation: ALICE.into(),
        position: f.messages(ALICE).pop().unwrap().position,
    };
    let receipts = |to: &str| {
        let state = f.server.state();
        let sent = state.sent.iter().filter(|sent| sent.to == to);
        sent.filter_map(|sent| match &sent.content {
            Proto::ReceiptMessage(receipt) => Some(receipt.timestamp.clone()),
            Proto::SyncMessage(sync) => {
                Some(sync.read.iter().map(|read| read.timestamp()).collect())
            }
            _ => None,
        })
        .collect::<Vec<_>>()
    };
    f.enqueue(read());
    f.sent().await;
    assert_eq!(f.chat(ALICE).unwrap().unread, 0);
    assert_eq!(receipts(ME), [[sent]]);
    assert!(receipts(ALICE).is_empty());

    send(&f.store, ALICE, "hello");
    let sent = f.say(ALICE, "how are you?");
    f.settled().await;
    f.sent().await;
    f.enqueue(read());
    f.sent().await;
    eventually("Alice learns it", || receipts(ALICE) == [[sent]]).await;

    // And not when the phone is set not to tell anybody.
    f.phone_tells(sync_message::Content::Configuration(sync::Configuration {
        read_receipts: Some(false),
        ..sync::Configuration::default()
    }));
    f.say(ALICE, "hello?");
    f.settled().await;
    f.enqueue(read());
    f.sent().await;
    assert_eq!(receipts(ALICE).len(), 1);
    assert_eq!(receipts(ME).len(), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn others_reading_and_typing_shows() {
    let f = fixture().await;
    f.say(ALICE, "hi");
    f.settled().await;
    send(&f.store, ALICE, "hello");
    f.sent().await;
    let (sent, _) = f.server.sent_to(ALICE)[0];
    let mut events = f.store.subscribe();
    let read = |sent| ReceiptMessage {
        r#type: Some(receipt_message::Type::Read as i32),
        timestamp: vec![sent],
    };
    f.server.deliver(EVE, read(sent));
    f.server.deliver(ALICE, read(sent));
    f.server.deliver(
        ALICE,
        TypingMessage {
            action: Some(typing_message::Action::Started as i32),
            ..TypingMessage::default()
        },
    );
    f.settled().await;
    let mut typing = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let ChatEvent::Ephemeral(Ephemeral::Typing { actor, .. }) = event {
            typing.push(actor);
        }
    }
    assert_eq!(typing, [ALICE]);
    let position = f.messages(ALICE).pop().unwrap().position;
    let chat = f.chat(ALICE).unwrap().id;
    assert_eq!(f.store.read_marker(chat, ALICE).unwrap(), Some(position));
    assert_eq!(f.store.read_marker(chat, EVE).unwrap(), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn contacts_and_groups_come_from_signals_own_list() {
    let server = Server::new(true);
    let record = |record| StorageRecord {
        record: Some(record),
    };
    let pinned = account_record::PinnedConversation {
        identifier: Some(account_record::pinned_conversation::Identifier::Contact(
            account_record::pinned_conversation::Contact {
                service_id: ALICE.into(),
                ..Default::default()
            },
        )),
    };
    {
        let mut state = server.state();
        state.records = Some(vec![
            record(storage_record::Record::Contact(ContactRecord {
                aci: ALICE.into(),
                given_name: "Alice".into(),
                family_name: "Example".into(),
                whitelisted: true,
                ..ContactRecord::default()
            })),
            record(storage_record::Record::Contact(ContactRecord {
                aci: BOB.into(),
                profile_key: vec![9; 32],
                whitelisted: true,
                archived: true,
                ..ContactRecord::default()
            })),
            record(storage_record::Record::Contact(ContactRecord {
                aci: EVE.into(),
                given_name: "Eve".into(),
                blocked: true,
                ..ContactRecord::default()
            })),
            record(storage_record::Record::GroupV2(GroupV2Record {
                master_key: vec![7; 32],
                muted_until_timestamp: u64::MAX,
                ..GroupV2Record::default()
            })),
            record(storage_record::Record::Account(AccountRecord {
                given_name: "Me".into(),
                read_receipts: true,
                profile_key: vec![8; 32],
                pinned_conversations: vec![pinned],
                ..AccountRecord::default()
            })),
        ]);
        state.names.insert(BOB.into(), "Bob".into());
    }
    let f = fixture_on(server).await;
    eventually("everybody has a name", || {
        let title = |id: &str| f.chat(id).map(|chat| chat.title).unwrap_or_default();
        title(ALICE) == "Alice Example" && title(BOB) == "Bob" && title(&the_group()) == "Book club"
    })
    .await;
    assert!(f.chat(ALICE).unwrap().pinned);
    assert!(f.chat(BOB).unwrap().archived);
    assert_eq!(f.chat(&the_group()).unwrap().muted_until, i64::MAX);
    let notes = f.chat(ME).unwrap();
    assert_eq!((&*notes.title, notes.to_self), ("Me", true));
    assert!(!f.chat(ALICE).unwrap().to_self);
    assert!(f.chat(EVE).is_none());
    f.say(EVE, "psst");
    f.settled().await;
    assert!(f.chat(EVE).is_none());
    assert!(f.server.state().key_refreshes > 0);
    send(&f.store, ALICE, "hi");
    f.sent().await;
    let (_, message) = f.server.sent_to(ALICE).pop().unwrap();
    assert_eq!(message.profile_key, Some(vec![8; 32]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn formatting_and_mentions_go_both_ways() {
    let f = fixture().await;
    let range = |start, length, value| BodyRange {
        start: Some(start),
        length: Some(length),
        associated_value: Some(value),
    };
    let bold = body_range::AssociatedValue::Style(body_range::Style::Bold as i32);
    let mention = body_range::AssociatedValue::MentionAci(ALICE.into());
    f.server.state().names.insert(ALICE.into(), "Alice".into());
    f.server.deliver(
        ALICE,
        DataMessage {
            profile_key: Some(vec![9; 32]),
            ..f.server.text(false, "hi")
        },
    );
    f.settled().await;
    eventually("she has a name", || {
        f.chat(ALICE).is_some_and(|chat| chat.title == "Alice")
    })
    .await;
    f.server.deliver(
        BOB,
        DataMessage {
            body_ranges: vec![range(3, 1, mention), range(5, 4, bold)],
            ..f.server.text(false, "😀 \u{FFFC} bold")
        },
    );
    f.settled().await;
    let content = f.messages(BOB)[0].content.clone();
    assert_eq!(content.text, "😀 @Alice bold");
    let covered: Vec<_> = content
        .entities
        .iter()
        .map(|entity| &content.text[entity.start..entity.end])
        .collect();
    assert_eq!(covered, ["@Alice", "bold"]);
    let (text, ranges) = to_signal(&content);
    assert_eq!(text, "😀 \u{FFFC} bold");
    let places: Vec<_> = ranges.iter().map(|r| (r.start(), r.length())).collect();
    assert_eq!(places, [(3, 1), (5, 4)]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reply_quotes_what_it_answers() {
    let f = fixture().await;
    let sent = f.say(ALICE, "tea or coffee?");
    f.settled().await;
    f.enqueue(Command::Send {
        conversation: ALICE.into(),
        content: Content::text("tea"),
        reply_to: Some(message_ref(ALICE, sent)),
        thread: None,
    });
    f.sent().await;
    let (at, message) = f.server.sent_to(ALICE).pop().unwrap();
    let quote = message.quote.clone().unwrap();
    assert_eq!((quote.id(), quote.text()), (sent, "tea or coffee?"));
    f.server.deliver(
        ALICE,
        DataMessage {
            quote: Some(libsignal_service::proto::data_message::Quote {
                id: Some(at),
                author_aci_binary: Some(id(ME).service_id_binary()),
                ..Default::default()
            }),
            ..f.server.text(false, "me too")
        },
    );
    f.settled().await;
    let last = f.messages(ALICE).pop().unwrap();
    assert_eq!(last.reply_to, Some(message_ref(ME, at)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_meron_cannot_show_is_named() {
    let f = fixture().await;
    f.server.deliver(
        ALICE,
        DataMessage {
            is_view_once: Some(true),
            ..f.server.text(false, "once")
        },
    );
    f.server.deliver(
        ALICE,
        DataMessage {
            poll_create: Some(PollCreate {
                question: Some("Lunch?".into()),
                ..PollCreate::default()
            }),
            ..DataMessage::default()
        },
    );
    f.server.deliver(
        ALICE,
        DataMessage {
            required_protocol_version: Some(99),
            ..DataMessage::default()
        },
    );
    f.settled().await;
    let messages = f.messages(ALICE);
    let kinds: Vec<_> = messages
        .iter()
        .map(|message| message.content.unsupported.as_deref().unwrap())
        .collect();
    assert_eq!(kinds, ["view_once", "poll", "newer_version"]);
    assert_eq!(f.texts(ALICE), ["", "Lunch?", ""]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_to_the_phone_number_arrives_too() {
    let f = fixture().await;
    let body = f.server.text(false, "found you by number");
    f.server
        .deliver_to(ALICE, Identity::Pni, body.into(), None, false);
    f.settled().await;
    assert_eq!(f.texts(ALICE), ["found you by number"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn who_wrote_to_the_phone_number_learns_whose_it_is() {
    let f = fixture().await;
    let answer = async |to: &str, text: &str| {
        send(&f.store, to, text);
        f.sent().await;
        let sent = f.server.sent_to(to).pop().unwrap().0;
        let state = f.server.state();
        let proves = |one: &&Sent| one.to == to && one.sent == sent;
        (sent, state.sent.iter().find(proves).unwrap().proves_number)
    };
    let delivered = |sent| ReceiptMessage {
        r#type: Some(receipt_message::Type::Delivery as i32),
        timestamp: vec![sent],
    };
    f.say(ALICE, "hi");
    f.say(BOB, "hi");
    f.settled().await;
    let (before, proved) = answer(ALICE, "hello").await;
    assert!(!proved);
    let body = f.server.text(false, "is this your number?");
    f.server
        .deliver_to(ALICE, Identity::Pni, body.into(), None, false);
    f.settled().await;
    assert!(answer(ALICE, "it is").await.1);
    assert!(!answer(BOB, "hello").await.1);
    // Until something that said so has arrived.
    f.server.deliver(ALICE, delivered(before));
    f.settled().await;
    let (told, proved) = answer(ALICE, "still me").await;
    assert!(proved);
    f.server.deliver(BOB, delivered(told));
    f.settled().await;
    assert!(answer(ALICE, "and still").await.1);
    f.server.deliver(ALICE, delivered(told));
    f.settled().await;
    assert!(!answer(ALICE, "you know me").await.1);
    // The server may say so instead.
    let body = f.server.text(false, "your number again");
    f.server
        .deliver_to(ALICE, Identity::Pni, body.into(), None, false);
    f.settled().await;
    f.server.deliver_receipt(ALICE, told);
    f.settled().await;
    let (told, proved) = answer(ALICE, "yes").await;
    assert!(proved);
    f.server.deliver_receipt(ALICE, told);
    f.settled().await;
    assert!(!answer(ALICE, "good").await.1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_who_was_answered_learns_whose_the_number_is() {
    let f = fixture_on(Server::new(true)).await;
    let proved = async |text: &str| {
        send(&f.store, &the_group(), text);
        f.sent().await;
        let sent = f.server.sent_to(ALICE).pop().unwrap().0;
        let state = f.server.state();
        let theirs = |one: &&Sent| one.to == ALICE && one.sent == sent;
        state.sent.iter().find(theirs).unwrap().proves_number
    };
    f.server.deliver(ALICE, f.server.text(true, "welcome, all"));
    let body = f.server.text(false, "is this you?");
    f.server
        .deliver_to(ALICE, Identity::Pni, body.into(), None, false);
    f.settled().await;
    // Neither what is said to all, nor what mends a session, answers her.
    assert!(!proved("hi, all").await);
    let before = f.server.state().sent.len();
    f.server
        .deliver_spoiled(ALICE, f.server.text(false, "garbled"));
    eventually("a new session is begun", || {
        let state = f.server.state();
        let mut since = state.sent[before..].iter();
        since.any(|one| {
            assert!(!one.proves_number);
            one.to == ALICE && matches!(one.content, Proto::NullMessage(_))
        })
    })
    .await;
    send(&f.store, ALICE, "it is");
    f.sent().await;
    assert!(proved("as I told Alice").await);
    let block = PrivateWrite {
        space: BLOCKED.into(),
        key: ALICE.into(),
        value: Some(b"0".to_vec()),
    };
    f.store.write_private(&[block]).unwrap();
    assert!(!proved("not for you").await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_account_goes_by_the_users_own_name() {
    let named = async |f: &Fixture, name: &str| {
        eventually("the account has a name", || {
            let adapter = f.server.signal_adapter(&f.store);
            adapter.name().unwrap().as_deref() == Some(name)
        })
        .await;
    };
    // From the profile, where Signal's records don't have it.
    let server = Server::new(false);
    server.state().names.insert(ME.into(), "Ada".into());
    named(&fixture_on(server).await, "Ada").await;

    let server = Server::new(false);
    server.state().records = Some(
        [
            storage_record::Record::Account(AccountRecord {
                given_name: "Ada".into(),
                family_name: "Example".into(),
                ..AccountRecord::default()
            }),
            storage_record::Record::Contact(ContactRecord {
                aci: ME.into(),
                system_given_name: "My number".into(),
                ..ContactRecord::default()
            }),
        ]
        .map(|record| StorageRecord {
            record: Some(record),
        })
        .into(),
    );
    named(&fixture_on(server).await, "Ada Example").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_senders_clock_cannot_put_a_message_in_the_future() {
    let f = fixture().await;
    let body = f.server.text(false, "from the future");
    let ahead = now_ms() as u64 + 10_000_000;
    f.server
        .deliver_to(ALICE, Identity::Aci, body.into(), Some(ahead), false);
    f.say(ALICE, "after");
    f.settled().await;
    assert_eq!(f.texts(ALICE), ["from the future", "after"]);
    assert!(f.chat(ALICE).unwrap().last_date <= now_ms());
    // It still goes by the time its sender gave it.
    f.server.deliver(
        ALICE,
        DataMessage {
            delete: Some(Delete {
                target_sent_timestamp: Some(ahead),
            }),
            ..DataMessage::default()
        },
    );
    f.settled().await;
    assert_eq!(f.texts(ALICE), ["after"]);
}

#[test]
fn no_two_messages_are_sent_at_the_same_time() {
    let account = Account::new();
    let adapter = Server::new(false).signal_adapter(&account.open());
    let mut last = 0;
    for count in [1, 1, 3, 1, 2, 1] {
        let first = adapter.shared.timestamps(count);
        assert!(first > last);
        last = first + count - 1;
    }
    assert!(last.abs_diff(now_ms() as u64) < 5_000);
}

#[test]
fn what_signal_would_refuse_is_refused_here() {
    let account = Account::new();
    let store = account.open();
    let server = Server::new(false);
    server.sign_in(&store);
    let adapter = server.signal_adapter(&store);
    let content = |text: &str| Command::Send {
        conversation: ALICE.into(),
        content: Content::text(text),
        reply_to: None,
        thread: None,
    };
    assert!(adapter.prepare("t", content(" ")).is_err());
    assert!(adapter.prepare("t", content(&"字".repeat(700))).is_err());
    assert!(adapter.prepare("t", content(&"a".repeat(2048))).is_ok());
    let delete = |for_everyone| Command::Delete {
        conversation: ALICE.into(),
        targets: vec![message_ref(ALICE, 1)],
        for_everyone,
    };
    assert!(adapter.prepare("t", delete(true)).is_err());
    assert!(adapter.prepare("t", delete(false)).is_ok());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn linking_shows_a_code_until_the_phone_scans_one() {
    let account = Account::new();
    let store = account.open();
    let server = Server::new(false);
    let adapter = server.signal_adapter(&store);
    let code = |step: AuthStep| match step {
        AuthStep::Qr { payload, .. } => payload,
        other => panic!("{other:?}"),
    };
    let first = code(adapter.authenticate(AuthInput::Start).await.unwrap());
    assert_eq!(
        code(adapter.authenticate(AuthInput::Poll).await.unwrap()),
        first
    );
    // Nobody came in time.
    server.state().scanned.send_replace(Some(false));
    let mut second = first.clone();
    for _ in 0..100 {
        if second != first {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        second = code(adapter.authenticate(AuthInput::Poll).await.unwrap());
    }
    assert_ne!(second, first);
    assert!(!adapter.is_signed_in().unwrap());
    assert!(store.private_all("aci.kyber_pre_key").unwrap().is_empty());

    server.state().scanned.send_replace(Some(true));
    let mut done = None;
    for _ in 0..100 {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        if let AuthStep::Done { remote_id, .. } =
            adapter.authenticate(AuthInput::Poll).await.unwrap()
        {
            done = Some(remote_id);
            break;
        }
    }
    assert_eq!(done.as_deref(), Some(ME));
    assert!(adapter.is_signed_in().unwrap());
    assert!(adapter.authenticate(AuthInput::Start).await.is_err());

    // And with that, it works.
    let mut f = Fixture {
        server,
        store,
        runtime: None,
        account,
    };
    f.start().await;
    f.say(ALICE, "welcome");
    f.settled().await;
    assert_eq!(f.texts(ALICE), ["welcome"]);
    f.stop().await;
    drop(f.store);
    assert_eq!(stored(&f.account.open())[ALICE].len(), 1);
}

/// Removed on the phone: nothing sent waits forever, and the account can go.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unlinked_device_says_so_instead_of_waiting() {
    let mut f = fixture().await;
    f.say(ALICE, "hi");
    f.settled().await;
    f.stop().await;
    let adapter = f.server.signal_adapter(&f.store);
    assert_eq!(adapter.identity().unwrap().as_deref(), Some(ME));
    f.server.state().unlinked = true;
    f.start().await;
    eventually("the account says it is unlinked", || {
        f.runtime.as_ref().unwrap().is_signed_out()
    })
    .await;
    send(&f.store, ALICE, "hello?");
    eventually("the message is refused", || {
        f.store.outbox().unwrap().first().map(|entry| entry.state) == Some(OutboxState::Failed)
    })
    .await;
    f.stop().await;
    adapter.sign_out().await.unwrap();
    assert_eq!(f.server.state().unlinks, 0);
}

fn group_message(key: &[u8], revision: u32, text: &str) -> DataMessage {
    DataMessage {
        body: Some(text.into()),
        group_v2: Some(GroupContextV2 {
            master_key: Some(key.to_vec()),
            revision: Some(revision),
            group_change: None,
        }),
        ..DataMessage::default()
    }
}

/// It would come again and again, and nothing after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_for_an_impossible_group_does_not_stop_the_rest() {
    let f = fixture().await;
    f.server.deliver(EVE, group_message(&[1, 2, 3], 1, "boo"));
    f.phone_tells(sync_message::Content::Sent(sync::Sent {
        timestamp: Some(5),
        message: Some(group_message(&[1, 2, 3], 1, "boo")),
        ..sync::Sent::default()
    }));
    f.say(ALICE, "hi");
    f.settled().await;
    assert_eq!(f.texts(ALICE), ["hi"]);
}

/// Neither by claiming that the group has changed nor by leaving it out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nobody_talks_their_way_into_a_group() {
    let f = fixture_on(Server::new(true)).await;
    let group = the_group();
    let key = f.server.state().group.master_key.clone();
    f.server
        .deliver(EVE, group_message(&key, u32::MAX, "let me in"));
    f.server.deliver(ALICE, group_message(&key, 1, "hi all"));
    let bobs = f.server.deliver(BOB, group_message(&key, 1, "hello"));
    f.settled().await;
    assert_eq!(f.texts(&group), ["hi all", "hello"]);

    // Bob still may say goodbye only as long as he is in it.
    {
        let mut state = f.server.state();
        state.group.revision = 2;
        state.group.members.retain(|member| member != BOB);
        state.group.announcements = true;
        state.group.members.push(EVE.into());
    }
    let mut delete = DataMessage {
        delete: Some(Delete {
            target_sent_timestamp: Some(bobs),
        }),
        ..group_message(&key, 2, "")
    };
    f.server.deliver(BOB, delete.clone());
    delete.group_v2 = None;
    f.server.deliver(BOB, delete);
    // Eve is a member now, and only admins may write.
    f.server.deliver(EVE, group_message(&key, 2, "buy this"));
    f.server.deliver(ALICE, group_message(&key, 2, "quiet"));
    f.settled().await;
    assert_eq!(f.texts(&group), ["hi all", "hello", "quiet"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_groups_timer_comes_with_the_group() {
    let f = fixture_on(Server::new(true)).await;
    let group = the_group();
    let key = f.server.state().group.master_key.clone();
    f.server.state().group.timer = 60;
    // A change to the group is an empty message that states no timer.
    f.server.deliver(ALICE, group_message(&key, 1, ""));
    f.server.deliver(ALICE, group_message(&key, 1, "hi all"));
    f.settled().await;
    send(&f.store, &group, "hello");
    f.sent().await;
    let (_, message) = f.server.sent_to(ALICE).pop().unwrap();
    assert_eq!(message.expire_timer, Some(60));
    f.store.remove_expired(now_ms() + 100_000).unwrap();
    assert_eq!(f.texts(&group), ["hi all"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blocked_people_get_nothing_again() {
    let f = fixture().await;
    f.say(ALICE, "hi");
    f.settled().await;
    send(&f.store, ALICE, "hello");
    f.sent().await;
    let (sent, _) = f.server.sent_to(ALICE)[0];
    f.phone_tells(sync_message::Content::Blocked(sync::Blocked {
        acis: vec![ALICE.into()],
        ..sync::Blocked::default()
    }));
    let error = DecryptionErrorMessage {
        ratchet_key: None,
        timestamp: Some(sent),
        device_id: Some(2),
    };
    f.server
        .deliver(ALICE, ContentBody::DecryptionErrorMessage(error));
    // Nor does a new phone bring them back up.
    f.server.new_phone(ALICE);
    f.say(ALICE, "it's me");
    f.settled().await;
    eventually("no work is left", || {
        f.store.next_job(i64::MAX).unwrap().is_none()
    })
    .await;
    assert_eq!(f.server.sent_to(ALICE).len(), 1);
    assert_eq!(f.texts(ALICE), ["hi", "hello"]);
}

/// Else a phone could still scan the code, for an account that is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn linking_ends_with_the_adapter() {
    let account = Account::new();
    let store = account.open();
    let server = Server::new(false);
    let adapter = server.signal_adapter(&store);
    adapter.authenticate(AuthInput::Start).await.unwrap();
    assert_eq!(server.state().scanned.receiver_count(), 1);
    drop(adapter);
    eventually("nobody waits for the phone", || {
        server.state().scanned.receiver_count() == 0
    })
    .await;
}

#[tokio::test]
async fn this_accounts_own_key_cannot_be_replaced() {
    let account = Account::new();
    let store = account.open();
    let mut rng = rand_09::rng();
    let (ours, other) = (
        IdentityKeyPair::generate(&mut rng),
        IdentityKeyPair::generate(&mut rng),
    );
    let own = Own {
        pair: ours,
        registration_id: 1,
        me: (ME.into(), *ours.identity_key()),
    };
    let mut keys = Keys::direct(store.clone(), Identity::Aci, Some(own));
    let address = |name: &str| ProtocolAddress::new(name.into(), DeviceId::try_from(9u8).unwrap());
    for (name, key, trusted) in [
        (ME, &ours, true),
        (ME, &other, false),
        (ALICE, &other, true),
    ] {
        for direction in [Direction::Sending, Direction::Receiving] {
            let result = keys
                .is_trusted_identity(&address(name), key.identity_key(), direction)
                .await;
            assert_eq!(result.unwrap(), trusted, "{name}");
        }
    }

    // Somebody else's new key is remembered until it was pointed out.
    for pair in [&ours, &other] {
        keys.save_identity(&address(ALICE), pair.identity_key())
            .await
            .unwrap();
    }
    let keys = Keys::direct(store.clone(), Identity::Aci, None);
    let (changed, told) = keys.changed().unwrap();
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].0, ALICE);
    store.write_private(&told).unwrap();
    assert!(keys.changed().unwrap().0.is_empty());
}

/// This device's clock may be ahead of the server's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_comes_after_what_it_answers() {
    let f = fixture().await;
    f.say(ALICE, "hi");
    f.settled().await;
    let (newest, name) = (f.messages(ALICE)[0].position, message_ref(ALICE, 1));
    let next = |received| next_position(&f.store, &name, ALICE, received).unwrap();
    assert_eq!(next(newest - 1000), newest + 1);
    assert_eq!(next(newest + 1000), newest + 1000);
    let known = f.messages(ALICE)[0].refs[0].clone();
    assert_eq!(
        next_position(&f.store, &known, ALICE, newest + 1000).unwrap(),
        newest
    );
    // Also when that was read and is gone.
    f.enqueue(Command::MarkRead {
        conversation: ALICE.into(),
        position: newest,
    });
    f.sent().await;
    f.enqueue(Command::Delete {
        conversation: ALICE.into(),
        targets: vec![known],
        for_everyone: false,
    });
    f.sent().await;
    assert!(f.messages(ALICE).is_empty());
    assert_eq!(next(newest - 1000), newest + 1);
}

#[test]
fn mentions_in_the_same_place_do_no_harm() {
    let mention = |start, end| Entity {
        start,
        end,
        kind: EntityKind::Mention {
            actor: ALICE.into(),
        },
    };
    let content = Content {
        entities: vec![mention(0, 4), mention(2, 7)],
        ..Content::text("abcdefg")
    };
    assert_eq!(to_signal(&content).0, "ab\u{FFFC}");
}

/// Linked again, Meron is another device, with keys and sessions of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_link_takes_over_the_account() {
    let f = fixture().await;
    f.say(ALICE, "hi");
    f.settled().await;
    send(&f.store, ALICE, "hello");
    f.sent().await;
    let spaces = [
        ("aci.session", format!("{ALICE}.1"), false),
        ("aci.identity", ALICE.to_string(), true),
        (ACCEPTED, ALICE.to_string(), true),
        (SENT, f.server.sent_to(ALICE)[0].0.to_string(), true),
        // Who is in a group now is to be asked again.
        (ASKED, "group:1".to_string(), false),
    ];
    let asked = super::account::write(ASKED, "group:1", Some(&()));
    f.store.write_private(&[asked.unwrap()]).unwrap();
    let there = |space: &str, key: &str| f.store.private(space, key).unwrap().is_some();
    for (space, key, _) in &spaces {
        assert!(there(space, key), "{space}");
    }
    let account = Account::new();
    let new = account.open();
    f.server.sign_in(&new);
    let adapter = f.server.signal_adapter(&new);
    f.store
        .adopt_session(&new, "again", |space| adapter.is_session(space))
        .unwrap();
    for (space, key, kept) in &spaces {
        assert_eq!(there(space, key), *kept, "{space}");
    }
    assert_eq!(
        f.store.private(ACCOUNT, "").unwrap(),
        new.private(ACCOUNT, "").unwrap()
    );
}

/// Signal has the files for some weeks. After that there is nothing to get.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_received_file_is_fetched_and_checked() {
    let f = fixture().await;
    let tree = f.server.store_file("image/jpeg", None, b"a tree".to_vec());
    let mut swapped = f.server.store_file("text/plain", None, b"one".to_vec());
    swapped.digest = tree.digest.clone();
    let mut gone = tree.clone();
    gone.attachment_identifier = Some(AttachmentIdentifier::CdnKey("long ago".into()));
    let sent = f.server.deliver(
        ALICE,
        DataMessage {
            attachments: vec![tree, swapped, gone],
            ..f.server.text(false, "look")
        },
    );
    f.settled().await;
    let row = f.messages(ALICE).remove(0);
    let adapter = f.server.signal_adapter(&f.store);
    let to = f.store.new_download().unwrap();
    let [tree, swapped, gone] = &row.content.media[..] else {
        panic!("three files");
    };
    let fetch = |media| adapter.download(ALICE, &row.refs[0], media, &to);
    fetch(tree).await.unwrap();
    assert_eq!(std::fs::read(&to).unwrap(), b"a tree");
    std::fs::remove_file(&to).unwrap();
    fetch(swapped).await.unwrap_err();
    let err = fetch(gone).await.unwrap_err();
    assert!(err.to_string().contains("no longer"));
    assert!(!to.exists());

    // An edit is of the words.
    f.server.deliver(
        ALICE,
        EditMessage {
            target_sent_timestamp: Some(sent),
            data_message: Some(f.server.text(false, "look at this")),
        },
    );
    f.settled().await;
    let edited = f.messages(ALICE).remove(0);
    assert_eq!(edited.content.text, "look at this");
    assert_eq!(edited.content.media, row.content.media);
}

fn send_file(f: &Fixture, to: &str, text: &str, bytes: &[u8]) -> i64 {
    let picked = f.account.dir.join("notes.txt");
    std::fs::write(&picked, bytes).unwrap();
    let media = f.store.import_file(&picked, "notes.txt", "text/plain");
    let command = Command::Send {
        conversation: to.into(),
        content: Content {
            media: vec![media.unwrap()],
            ..Content::text(text)
        },
        reply_to: None,
        thread: None,
    };
    f.store.enqueue(command, now_ms()).unwrap().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_is_uploaded_once_and_stays_with_its_message() {
    let f = fixture().await;
    f.say(ALICE, "hi");
    f.settled().await;
    // Tried twice.
    f.server.fail_next_send(SendFault::LostSend);
    let id = send_file(&f, ALICE, "", b"hello");
    f.sent().await;
    assert_eq!(f.server.state().uploads, 1);
    let (_, message) = f.server.sent_to(ALICE).remove(0);
    assert_eq!(message.body, None);
    let [file] = &message.attachments[..] else {
        panic!("one file");
    };
    assert_eq!((file.file_name(), file.size()), ("notes.txt", 5));

    // What it says about the file is enough to get it back.
    let row = f.store.message(id).unwrap().unwrap();
    let media = &row.content.media[0];
    let kept = f.store.file(id, media).unwrap();
    assert_eq!(std::fs::read(&kept).unwrap(), b"hello");
    let to = f.store.new_download().unwrap();
    let adapter = f.server.signal_adapter(&f.store);
    adapter
        .download(ALICE, &row.refs[0], media, &to)
        .await
        .unwrap();
    assert_eq!(std::fs::read(&to).unwrap(), b"hello");

    f.enqueue(Command::Edit {
        conversation: ALICE.into(),
        target: row.refs[0].clone(),
        content: Content::text("my notes"),
    });
    f.sent().await;
    let edit = f.server.state().sent.iter().find_map(|sent| {
        let Proto::EditMessage(edit) = &sent.content else {
            return None;
        };
        edit.data_message.clone()
    });
    assert_eq!(edit.unwrap().attachments, message.attachments);
    let row = f.store.message(id).unwrap().unwrap();
    assert_eq!(row.content.text, "my notes");
    assert_eq!(f.store.file(id, &row.content.media[0]), Some(kept));

    // Where a photo was taken stays here.
    let photo = b"\xff\xd8\xff\xfe\0\x06home\xff\xd9";
    let id = send_file(&f, ALICE, "", photo);
    f.sent().await;
    let (_, message) = f.server.sent_to(ALICE).pop().unwrap();
    assert_eq!(message.attachments[0].size(), 12);
    let row = f.store.message(id).unwrap().unwrap();
    let media = &row.content.media[0];
    let fetch = adapter.download(ALICE, &row.refs[0], media, &to);
    fetch.await.unwrap();
    // Where it was put is not kept any longer than the message.
    assert!(f.store.private_all(UPLOADED).unwrap().is_empty());
    let there = std::fs::read(&to).unwrap();
    assert_eq!(there, b"\xff\xd8\xff\xef\0\x06\0\0\0\0\xff\xd9");
    let kept = f.store.file(id, &row.content.media[0]).unwrap();
    assert_eq!(std::fs::read(kept).unwrap(), photo);

    let id = send_file(&f, ALICE, "", b"too large");
    eventually("it is refused", || {
        f.store.message(id).unwrap().unwrap().state == MessageState::Failed
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_voice_message_is_sent_as_one() {
    let f = fixture().await;
    f.say(ALICE, "hi");
    f.settled().await;
    let picked = f.account.dir.join("note.m4a");
    std::fs::write(&picked, b"hello").unwrap();
    let media = f.store.import_file(&picked, "note.m4a", "audio/mp4");
    let media = Media {
        kind: MediaKind::Voice,
        duration_ms: 1500,
        ..media.unwrap()
    };
    f.enqueue(Command::Send {
        conversation: ALICE.into(),
        content: Content {
            media: vec![media],
            ..Content::default()
        },
        reply_to: None,
        thread: None,
    });
    f.sent().await;
    let (_, message) = f.server.sent_to(ALICE).remove(0);
    let file = &message.attachments[0];
    let voice = AttachmentPointerFlags::VoiceMessage as u32;
    assert_eq!((file.flags(), file.file_name()), (voice, ""));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_they_could_not_get_is_sent_to_them_again() {
    let f = fixture().await;
    f.say(ALICE, "hi");
    f.settled().await;
    send_file(&f, ALICE, "", b"hello");
    f.sent().await;
    let first = f.server.sent_to(ALICE).remove(0);
    f.server.deliver(
        ALICE,
        ContentBody::DecryptionErrorMessage(DecryptionErrorMessage {
            ratchet_key: None,
            timestamp: Some(first.0),
            device_id: Some(2),
        }),
    );
    eventually("it is sent again", || f.server.sent_to(ALICE).len() == 2).await;
    let again = f.server.sent_to(ALICE).remove(1);
    assert_eq!(again.0, first.0);
    assert_eq!(again.1.attachments, first.1.attachments);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_group_is_asked_who_is_in_it_and_an_edit_goes_to_those_who_were() {
    let f = fixture_on(Server::new(true)).await;
    let group = the_group();
    f.server.deliver(ALICE, f.server.text(true, "hi all"));
    eventually("the group is known", || {
        f.chat(&group).is_some_and(|chat| chat.capabilities.send)
    })
    .await;
    // Linked again since: nobody knows who is still in it.
    let forget = PrivateWrite {
        space: ASKED.into(),
        key: group.clone(),
        value: None,
    };
    f.store.write_private(&[forget]).unwrap();
    let accepted = super::account::write(ACCEPTED, &group, Some(&()));
    f.store.write_private(&[accepted.unwrap()]).unwrap();
    let typing = async |active| {
        let runtime = f.runtime.as_ref().unwrap();
        runtime.typing(&group, active).await.unwrap();
        let state = f.server.state();
        let told = state.sent.iter();
        told.filter(|sent| matches!(sent.content, Proto::TypingMessage(_)))
            .count()
    };
    assert_eq!(typing(true).await, 0);
    assert_eq!(typing(false).await, 0);
    let id = send_file(&f, &group, "", b"hello");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(f.server.sent_to(ALICE).is_empty());
    let sink = f.store.clone();
    let asked = super::account::write(ASKED, &group, Some(&()));
    sink.write_private(&[asked.unwrap()]).unwrap();
    f.sent().await;
    assert_eq!(f.server.sent_to(ALICE).len(), 1);
    assert!(typing(true).await > 0);

    // As if Bob had joined after that.
    let row = f.store.message(id).unwrap().unwrap();
    let (_, sent) = super::convert::parse_ref(&row.refs[0]).unwrap();
    let reached = super::account::write(SENT, &sent.to_string(), Some(&[ALICE]));
    f.store.write_private(&[reached.unwrap()]).unwrap();
    f.enqueue(Command::Edit {
        conversation: group,
        target: row.refs[0].clone(),
        content: Content::text("my notes"),
    });
    f.sent().await;
    let state = f.server.state();
    let edits = state
        .sent
        .iter()
        .filter(|sent| matches!(sent.content, Proto::EditMessage(_)));
    let to: Vec<_> = edits.map(|sent| sent.to.clone()).collect();
    assert_eq!(to, [ALICE]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_of_what_the_phone_sent_goes_to_those_who_got_it() {
    let f = fixture_on(Server::new(true)).await;
    let group = the_group();
    f.server.deliver(ALICE, f.server.text(true, "hi all"));
    eventually("the group is known", || {
        f.chat(&group).is_some_and(|chat| chat.capabilities.send)
    })
    .await;
    let from_phone = |at: u64, to: &[&str]| {
        let file = f.server.store_file("text/plain", None, b"hello".to_vec());
        f.phone_tells(sync_message::Content::Sent(sync::Sent {
            timestamp: Some(at),
            message: Some(DataMessage {
                attachments: vec![file],
                ..f.server.text(true, "notes")
            }),
            unidentified_status: to
                .iter()
                .map(|id| sync::sent::UnidentifiedDeliveryStatus {
                    destination_service_id: Some(id.to_string()),
                    ..Default::default()
                })
                .collect(),
            ..sync::Sent::default()
        }));
    };
    let edit = |text: &str| {
        let row = f.messages(&group).pop().unwrap();
        f.enqueue(Command::Edit {
            conversation: group.clone(),
            target: row.refs[0].clone(),
            content: Content::text(text),
        });
    };
    let edited = || {
        let state = f.server.state();
        let edits = state
            .sent
            .iter()
            .filter(|sent| matches!(sent.content, Proto::EditMessage(_)));
        edits.map(|sent| sent.to.clone()).collect::<Vec<_>>()
    };
    let at = now_ms() as u64;
    from_phone(at, &[ALICE]);
    f.settled().await;
    edit("my notes");
    f.sent().await;
    assert_eq!(edited(), [ALICE]);

    // Others would ignore it by now.
    from_phone(at - super::send::CHANGE_FOR as u64, &[ALICE]);
    f.settled().await;
    let old = f.messages(&group).remove(0);
    f.enqueue(Command::Edit {
        conversation: group.clone(),
        target: old.refs[0].clone(),
        content: Content::text("old notes"),
    });
    f.sent().await;
    assert_eq!(edited(), [ALICE]);
    let posted = f.server.state().sent.len();
    f.enqueue(Command::Delete {
        conversation: group.clone(),
        targets: vec![old.refs[0].clone()],
        for_everyone: true,
    });
    f.sent().await;
    assert_eq!(f.server.state().sent.len(), posted);
    assert_eq!(f.messages(&group).remove(0).refs, old.refs);

    // Nobody knows who got this one.
    from_phone(at + 5000, &[]);
    f.settled().await;
    edit("more notes");
    f.sent().await;
    assert_eq!(edited(), [ALICE]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_begins_with_a_username() {
    let mut fixture = fixture().await;
    let usernames = [("ada.42".to_string(), ALICE.to_string())];
    fixture.server.state().usernames.extend(usernames);
    let write_to = async |fixture: &Fixture, who: &str| {
        let address = who.to_string();
        let runtime = fixture.runtime.as_ref().unwrap();
        runtime.act(Action::Join { address }).await
    };
    fixture.say(BOB, "hi");
    eventually("it is connected", || fixture.chat(BOB).is_some()).await;
    for wrong in ["ada", "+1 555 010 0100", "bob.42"] {
        assert!(write_to(&fixture, wrong).await.is_err(), "{wrong}");
    }
    let made = write_to(&fixture, "@ada.42").await.unwrap();
    assert_eq!(made.as_deref(), Some(ALICE));
    let chat = fixture.chat(ALICE).unwrap();
    assert!(chat.capabilities.send);
    assert_eq!(chat.title, "ada.42");

    // Their own name comes with their first message.
    let names = [(ALICE.to_string(), "Ada".to_string())];
    fixture.server.state().names.extend(names);
    let mut hello = fixture.server.text(false, "hello");
    hello.profile_key = Some(vec![7; 32]);
    fixture.server.deliver(ALICE, hello);
    eventually("it has their name", || {
        fixture.chat(ALICE).unwrap().title == "Ada"
    })
    .await;

    // What the user calls them on the phone stays.
    let usernames = [("eve.77".to_string(), EVE.to_string())];
    fixture.server.state().usernames.extend(usernames);
    write_to(&fixture, "eve.77").await.unwrap();
    fixture.stop().await;
    let contact = ContactRecord {
        aci: EVE.into(),
        given_name: "Eve from work".into(),
        whitelisted: true,
        ..ContactRecord::default()
    };
    fixture.server.state().records = Some(vec![StorageRecord {
        record: Some(storage_record::Record::Contact(contact)),
    }]);
    fixture.start().await;
    let title = |fixture: &Fixture| fixture.chat(EVE).unwrap().title;
    eventually("she is a contact", || title(&fixture) == "Eve from work").await;
    let names = [(EVE.to_string(), "Eve".to_string())];
    fixture.server.state().names.extend(names);
    let mut hello = fixture.server.text(false, "hello");
    hello.profile_key = Some(vec![7; 32]);
    fixture.server.deliver(EVE, hello);
    fixture.settled().await;
    let looked_up = fixture.store.private(super::account::LOOKED_UP, EVE);
    assert!(looked_up.unwrap().is_none());
    assert_eq!(title(&fixture), "Eve from work");
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn others_see_that_one_is_writing() {
    use libsignal_service::proto::typing_message::Action;
    let f = fixture().await;
    let runtime = || f.runtime.as_ref().unwrap();
    let told = || -> Vec<(String, Action, bool)> {
        let state = f.server.state();
        let sent = state.sent.iter().filter_map(|sent| {
            let Proto::TypingMessage(typing) = &sent.content else {
                return None;
            };
            assert_eq!(typing.timestamp, Some(sent.sent));
            Some((sent.to.clone(), typing.action(), typing.group_id.is_some()))
        });
        sent.collect()
    };
    // Not a stranger.
    f.say(BOB, "hi");
    f.idle().await;
    runtime().typing(BOB, true).await.unwrap();
    runtime().typing(BOB, false).await.unwrap();
    assert_eq!(told(), []);

    send(&f.store, BOB, "hello");
    f.idle().await;
    // Once is enough for a while, and nobody hears twice that it is over.
    for active in [true, true, false, false] {
        runtime().typing(BOB, active).await.unwrap();
    }
    let bob = |action| (BOB.to_string(), action, false);
    assert_eq!(told(), [bob(Action::Started), bob(Action::Stopped)]);

    let mut account = super::account::Account::load(&f.store).unwrap().unwrap();
    account.typing_indicators = Some(false);
    f.store.write_private(&[account.write().unwrap()]).unwrap();
    runtime().typing(BOB, true).await.unwrap();
    assert_eq!(told().len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn links_say_where_they_lead() {
    let f = fixture().await;
    let image = f.server.store_file("image/jpeg", None, b"a tree".to_vec());
    let link = |url: &str| Preview {
        url: Some(url.into()),
        title: Some("Garden".into()),
        image: Some(image.clone()),
        ..Preview::default()
    };
    // Its sender could say anything of a link that isn't there.
    for url in ["https://example.org/a", "https://other.example/"] {
        f.server.deliver(
            ALICE,
            DataMessage {
                preview: vec![link(url)],
                ..f.server.text(false, "see https://example.org/a")
            },
        );
    }
    f.settled().await;
    let messages = f.messages(ALICE);
    let preview = messages[0].content.preview.as_ref().unwrap();
    assert_eq!(preview.title, "Garden");
    assert_eq!(messages[1].content.preview, None);
    let adapter = f.server.signal_adapter(&f.store);
    let to = f.store.new_download().unwrap();
    let picture = preview.picture.as_ref().unwrap();
    let fetch = adapter.download(ALICE, &messages[0].refs[0], picture, &to);
    fetch.await.unwrap();
    assert_eq!(std::fs::read(&to).unwrap(), b"a tree");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pictures_come_from_profiles_and_groups() {
    let mut f = fixture_on(Server::new(true)).await;
    f.server.deliver(ALICE, f.server.text(true, "hi all"));
    f.settled().await;
    for of in [ALICE, ME, "group"] {
        let face = (format!("{of}'s"), b"a face".to_vec());
        f.server.state().pictures.insert(of.into(), face);
    }
    eventually("the group is known", || f.chat(&the_group()).is_some()).await;
    f.stop().await;
    let adapter = Arc::new(f.server.signal_adapter(&f.store));
    let runtime = AccountRuntime::start(f.store.clone(), adapter.clone());
    f.runtime = Some(runtime.await.unwrap());
    f.server.deliver(ALICE, f.server.text(true, "hi again"));
    f.settled().await;
    for (name, id) in [(ALICE, ALICE), (ME, ME), (&the_group(), "group")] {
        let id = format!("{id}'s");
        let image = b"a face".to_vec();
        let new = Picture::New {
            id: id.clone(),
            image,
        };
        assert_eq!(adapter.picture_of(name, None, "").await.unwrap(), new);
        let same = adapter.picture_of(name, None, &id).await.unwrap();
        assert_eq!(same, Picture::Same);
    }
    // Nobody who shared their profile.
    let none = adapter.picture_of(EVE, None, "").await.unwrap();
    assert_eq!(none, Picture::Without);

    // Once her key is known there may be one, and it isn't news twice.
    let mut batch = ChangeBatch::default();
    super::library::learn_key(&f.store, &mut batch, EVE, &[6; 32]).unwrap();
    let asks = Change::Picture {
        of: EVE.into(),
        source: None,
    };
    assert_eq!(batch.changes, [asks]);
    f.store.write_private(&batch.private).unwrap();
    let mut batch = ChangeBatch::default();
    super::library::learn_key(&f.store, &mut batch, EVE, &[6; 32]).unwrap();
    assert!(batch.changes.is_empty() && batch.private.is_empty());
}

/// With Signal's own list here, so that strangers can be told apart.
async fn listed(group: bool, records: Vec<storage_record::Record>) -> Fixture {
    let server = Server::new(group);
    let records = records.into_iter().map(|record| StorageRecord {
        record: Some(record),
    });
    server.state().records = Some(records.collect());
    let f = fixture_on(server).await;
    eventually("the list is here", || {
        let version = f.store.private(super::account::STORAGE, "version");
        version.unwrap().is_some()
    })
    .await;
    f
}

impl Fixture {
    async fn act(&self, action: Action) -> anyhow::Result<Option<String>> {
        self.runtime.as_ref().unwrap().act(action).await
    }

    fn is_request(&self, conversation: &str) -> bool {
        self.chat(conversation).unwrap().requested
    }

    /// What this account's other devices were told about strangers.
    fn answers(&self) -> Vec<sync::message_request_response::Type> {
        let state = self.server.state();
        let answers = state.sent.iter().filter_map(|sent| match &sent.content {
            Proto::SyncMessage(sync) => match &sync.content {
                Some(sync_message::Content::MessageRequestResponse(answer)) => {
                    assert_eq!(sent.to, ME);
                    Some(answer.r#type())
                }
                _ => None,
            },
            _ => None,
        });
        answers.collect()
    }
}

fn response(who: &str, kind: sync::message_request_response::Type) -> sync_message::Content {
    sync_message::Content::MessageRequestResponse(sync::MessageRequestResponse {
        thread_aci: Some(who.into()),
        r#type: Some(kind as i32),
        ..sync::MessageRequestResponse::default()
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stranger_waits_for_an_answer() {
    use sync::message_request_response::Type;
    let known = |aci: &str, whitelisted, system: &str| {
        storage_record::Record::Contact(ContactRecord {
            aci: aci.into(),
            whitelisted,
            system_given_name: system.into(),
            ..ContactRecord::default()
        })
    };
    let f = listed(
        false,
        vec![known(ALICE, true, ""), known(BOB, false, "Bob")],
    )
    .await;
    for who in [ALICE, BOB, EVE] {
        f.say(who, "hi");
    }
    f.settled().await;
    assert_eq!(
        [ALICE, BOB, EVE].map(|who| f.is_request(who)),
        [false, false, true]
    );

    let accept = || Action::Accept {
        conversation: EVE.into(),
    };
    f.act(accept()).await.unwrap();
    assert!(!f.is_request(EVE));
    assert_eq!(f.answers(), [Type::Accept]);
    // Nothing went to her.
    assert!(f.server.sent_to(EVE).is_empty());
    f.say(EVE, "still there?");
    f.settled().await;
    assert!(!f.is_request(EVE));
    // It is too late for that.
    let decline = Action::Decline {
        conversation: EVE.into(),
        block: true,
    };
    assert!(f.act(decline).await.is_err());
    assert_eq!(f.texts(EVE), ["hi", "still there?"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_declined_stranger_can_ask_again_and_a_blocked_one_cannot() {
    use sync::message_request_response::Type;
    let f = listed(false, Vec::new()).await;
    let decline = |block| Action::Decline {
        conversation: EVE.into(),
        block,
    };
    f.say(EVE, "buy this");
    f.settled().await;
    // The phone has to hear of it.
    f.server.state().unreachable.insert(ME.into());
    assert!(f.act(decline(false)).await.is_err());
    assert!(f.is_request(EVE));
    f.server.state().unreachable.clear();
    f.act(decline(false)).await.unwrap();
    assert!(f.chat(EVE).is_none());
    assert_eq!(f.store.unread_messages().unwrap(), 0);

    f.say(EVE, "please");
    f.settled().await;
    assert!(f.is_request(EVE));
    assert_eq!(f.texts(EVE), ["please"]);
    f.act(decline(true)).await.unwrap();
    // A list from before the phone knew of that.
    f.phone_tells(sync_message::Content::Blocked(sync::Blocked::default()));
    f.say(EVE, "now");
    f.settled().await;
    assert!(f.chat(EVE).is_none());
    assert_eq!(f.answers(), [Type::Delete, Type::BlockAndDelete]);
    // A later one counts, even if none had her in it.
    let long_ago = super::account::write(BLOCKED, EVE, Some(&(now_ms() - 60 * 60 * 1000)));
    f.store.write_private(&[long_ago.unwrap()]).unwrap();
    f.phone_tells(sync_message::Content::Blocked(sync::Blocked::default()));
    f.say(EVE, "thanks");
    f.settled().await;
    assert!(f.is_request(EVE));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn answers_from_the_phone_count_here() {
    use sync::message_request_response::Type;
    let f = listed(false, Vec::new()).await;
    for who in [ALICE, BOB, EVE] {
        f.say(who, "hi");
    }
    f.settled().await;
    f.phone_tells(response(ALICE, Type::Accept));
    f.phone_tells(response(BOB, Type::Delete));
    f.phone_tells(response(EVE, Type::Block));
    f.settled().await;
    assert!(!f.is_request(ALICE));
    assert!(f.chat(BOB).is_none() && f.chat(EVE).is_none());
    // Unblocked, with what she wrote before.
    f.phone_tells(response(EVE, Type::Accept));
    f.say(EVE, "thanks");
    f.settled().await;
    assert!(!f.is_request(EVE));
    assert_eq!(f.texts(EVE), ["hi", "thanks"]);

    // So does writing to them there.
    f.say(BOB, "me again");
    f.settled().await;
    assert!(f.is_request(BOB));
    f.phone_tells(sync_message::Content::Sent(sync::Sent {
        destination_service_id: Some(BOB.into()),
        timestamp: Some(now_ms() as u64),
        message: Some(f.server.text(false, "hello")),
        ..sync::Sent::default()
    }));
    f.settled().await;
    assert!(!f.is_request(BOB));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn somebody_who_wrote_before_the_list_was_here_is_a_stranger_too() {
    let mut f = fixture().await;
    f.say(EVE, "hi");
    f.settled().await;
    assert!(!f.is_request(EVE));
    f.stop().await;
    let eve = ContactRecord {
        aci: EVE.into(),
        ..ContactRecord::default()
    };
    f.server.state().records = Some(vec![StorageRecord {
        record: Some(storage_record::Record::Contact(eve)),
    }]);
    f.start().await;
    eventually("she is a stranger", || f.is_request(EVE)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_strangers_group_is_left_when_declined() {
    let mut f = listed(true, Vec::new()).await;
    let group = the_group();
    f.server
        .deliver(EVE, f.server.text(false, "not in the group"));
    f.server.deliver(ALICE, f.server.text(true, "welcome"));
    f.settled().await;
    assert!(f.is_request(&group));
    let decline = || Action::Decline {
        conversation: group.clone(),
        block: false,
    };
    // As long as nobody knows the group it can't be left.
    let kept = [super::account::GROUPS, ASKED].map(|space| {
        let value = f.store.private(space, &group).unwrap();
        assert!(value.is_some());
        PrivateWrite {
            space: space.into(),
            key: group.clone(),
            value,
        }
    });
    let without = kept.clone().map(|write| PrivateWrite {
        value: None,
        ..write
    });
    f.store.write_private(&without).unwrap();
    assert!(f.act(decline()).await.is_err());
    assert!(f.is_request(&group) && f.answers().is_empty());
    f.store.write_private(&kept).unwrap();
    // The group is left, and only then the connection breaks.
    f.server.state().unreachable.insert(ME.into());
    assert!(f.act(decline()).await.is_err());
    f.server.state().unreachable.clear();
    f.act(decline()).await.unwrap();
    assert!(f.chat(&group).is_none());
    assert!(!f.server.state().group.has(ME));
    eventually("the others know", || {
        [ALICE, BOB]
            .iter()
            .all(|who| !f.server.sent_to(who).is_empty())
    })
    .await;
    let (_, told) = f.server.sent_to(ALICE).pop().unwrap();
    assert!(told.profile_key.is_none() && told.body.is_none());
    assert_eq!(told.group_v2.unwrap().group_change, Some(b"left".to_vec()));
    f.server.deliver(ALICE, f.server.text(true, "bye"));
    f.settled().await;
    assert!(f.chat(&group).is_none());

    // Signal's list still has it, and then a friend brings the user back.
    f.stop().await;
    let forget = super::account::write::<()>(super::account::STORAGE, "version", None);
    f.store.write_private(&[forget.unwrap()]).unwrap();
    let left = storage_record::Record::GroupV2(GroupV2Record {
        master_key: vec![7; 32],
        ..GroupV2Record::default()
    });
    let bob = storage_record::Record::Contact(ContactRecord {
        aci: BOB.into(),
        whitelisted: true,
        ..ContactRecord::default()
    });
    let records = [left, bob].map(|record| StorageRecord {
        record: Some(record),
    });
    f.server.state().records = Some(records.into());
    f.start().await;
    eventually("Bob is a friend", || {
        f.store.private(ACCEPTED, BOB).unwrap().is_some()
    })
    .await;
    assert!(f.chat(&group).is_none());
    {
        let mut state = f.server.state();
        state.group.members.push(ME.into());
        state.group.revision += 1;
    }
    f.server.deliver(BOB, f.server.text(true, "come back"));
    f.settled().await;
    assert_eq!(f.texts(&group), ["come back"]);
    assert!(!f.is_request(&group));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_friends_group_is_no_request() {
    let alice = storage_record::Record::Contact(ContactRecord {
        aci: ALICE.into(),
        whitelisted: true,
        ..ContactRecord::default()
    });
    let f = listed(true, vec![alice]).await;
    f.server.deliver(ALICE, f.server.text(true, "welcome"));
    f.server.deliver(BOB, f.server.text(true, "who are you?"));
    f.settled().await;
    assert_eq!(f.texts(&the_group()), ["welcome", "who are you?"]);
    assert!(!f.is_request(&the_group()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_picture_of_ones_own_is_noticed() {
    let f = fixture().await;
    let changed = f.store.own_picture.clone();
    f.phone_tells(sync_message::Content::FetchLatest(sync::FetchLatest {
        r#type: Some(sync::fetch_latest::Type::LocalProfile as i32),
    }));
    let told = tokio::time::timeout(std::time::Duration::from_secs(5), changed.notified());
    told.await.expect("nobody was told");
    // Somebody else's says nothing about it.
    let mut hello = f.server.text(false, "hi");
    hello.profile_key = Some(vec![7; 32]);
    f.server.deliver(ALICE, hello);
    f.settled().await;
    let told = tokio::time::timeout(std::time::Duration::from_millis(50), changed.notified());
    assert!(told.await.is_err());
}
