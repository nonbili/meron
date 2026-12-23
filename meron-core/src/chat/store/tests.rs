use super::*;
use crate::chat::adapter::{ChangeBatch, Outcome, Receipt};
use crate::chat::model::*;
use crate::chat::search::search;
use crate::test_support::TempDir;

const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
const OTHER_KEY: &str = "ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100";

struct Fixture {
    // Before the directory, so it closes first.
    store: Arc<ChatStore>,
    generation: i64,
    dir: TempDir,
}

fn fixture() -> Fixture {
    let dir = TempDir::new("chat-store");
    let store = Arc::new(ChatStore::open(&dir.join("chat.db"), KEY).unwrap());
    let generation = store.begin_run().unwrap();
    Fixture {
        store,
        generation,
        dir,
    }
}

impl Fixture {
    fn commit(&self, changes: Vec<Change>) {
        self.store
            .commit(self.generation, ChangeBatch::new(changes))
            .unwrap();
    }

    fn room(&self) -> ConversationRow {
        self.store.conversations(false).unwrap().remove(0)
    }

    fn messages(&self) -> Vec<MessageRow> {
        self.store.timeline(self.room().id, None, 100).unwrap()
    }

    fn texts(&self) -> Vec<String> {
        self.messages()
            .into_iter()
            .map(|message| message.content.text)
            .collect()
    }
}

fn target(id: i64) -> RemoteRef {
    RemoteRef::new("", id.to_string())
}

fn message(id: i64, text: &str) -> RemoteMessage {
    RemoteMessage {
        refs: vec![target(id)],
        sender: Some("grace".into()),
        ..RemoteMessage::new("room", id, id * 1000, Content::text(text))
    }
}

#[test]
fn the_database_is_encrypted_and_tied_to_its_key() {
    let Fixture { store, dir, .. } = fixture();
    let path = dir.join("chat.db");
    store
        .write_private(&[PrivateWrite {
            space: "auth".into(),
            key: "1".into(),
            value: Some(b"login key".to_vec()),
        }])
        .unwrap();
    drop(store);
    let bytes = std::fs::read(&path).unwrap();
    assert!(!bytes.starts_with(b"SQLite format 3"));
    assert!(ChatStore::open(&path, OTHER_KEY).is_err());
    assert!(ChatStore::open(&path, "").is_err());
    let store = ChatStore::open(&path, KEY).unwrap();
    assert_eq!(
        store.private("auth", "1").unwrap(),
        Some(b"login key".to_vec())
    );
}

#[test]
fn a_plaintext_database_is_refused_rather_than_used() {
    let dir = TempDir::new("chat-store");
    let path = dir.join("chat.db");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE t (x)")
        .unwrap();
    assert!(ChatStore::open(&path, KEY).is_err());
}

#[test]
fn a_database_from_a_newer_meron_is_left_alone() {
    let Fixture { store, dir, .. } = fixture();
    let path = dir.join("chat.db");
    store
        .conn()
        .pragma_update(None, "user_version", 999)
        .unwrap();
    drop(store);
    let err = ChatStore::open(&path, KEY).err().unwrap();
    assert!(err.downcast_ref::<crate::store::NewerSchema>().is_some());
}

#[test]
fn what_is_private_is_not_printed() {
    let write = PrivateWrite {
        space: "auth".into(),
        key: "2".into(),
        value: Some(b"secret".to_vec()),
    };
    assert_eq!(format!("{write:?}"), "PrivateWrite(auth/2)");
}

#[test]
fn applying_changes_twice_is_applying_them_once() {
    let f = fixture();
    let changes = vec![
        Change::Conversation(ConversationPatch {
            title: Some("Room".into()),
            ..ConversationPatch::new("room")
        }),
        Change::Message(message(1, "one")),
        Change::Message(message(2, "two")),
        Change::Reacted {
            target: target(1),
            actor: "ada".into(),
            key: "👍".into(),
            added: true,
        },
        Change::Edited {
            target: target(2),
            revision: 5,
            content: Content::text("two!"),
        },
        Change::Deleted(vec![target(1)]),
    ];
    f.commit(changes.clone());
    let (room, messages) = (f.room(), f.messages());
    assert_eq!(room.unread, 1);
    f.commit(changes);
    assert_eq!((f.room(), f.messages()), (room, messages));
    assert_eq!(f.texts(), ["two!"]);
}

#[test]
fn changes_can_arrive_before_their_message() {
    let f = fixture();
    f.commit(vec![
        Change::Edited {
            target: target(1),
            revision: 7,
            content: Content::text("edited"),
        },
        Change::Reacted {
            target: target(1),
            actor: "ada".into(),
            key: "🎉".into(),
            added: true,
        },
        Change::Deleted(vec![target(2)]),
    ]);
    f.commit(vec![
        Change::Message(message(1, "original")),
        Change::Message(message(2, "deleted already")),
    ]);
    let messages = f.messages();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].content.text, "edited");
    assert!(messages[0].edited);
    assert_eq!(messages[0].reactions[0].key, "🎉");
}

#[test]
fn an_older_copy_does_not_replace_a_newer_one() {
    let f = fixture();
    let copy = |revision, text| {
        Change::Message(RemoteMessage {
            revision,
            ..message(1, text)
        })
    };
    f.commit(vec![copy(0, "a"), copy(2, "c"), copy(1, "b")]);
    assert_eq!(f.texts(), ["c"]);
}

#[test]
fn a_message_is_filled_in_once_it_can_be_decrypted() {
    let f = fixture();
    let locked = RemoteMessage {
        undecryptable: true,
        ..message(1, "")
    };
    f.commit(vec![Change::Message(locked.clone())]);
    assert_eq!(f.messages()[0].state, MessageState::Undecryptable);
    f.commit(vec![Change::Message(message(1, "readable"))]);
    // Seen again from a source without the key.
    f.commit(vec![Change::Message(locked)]);
    assert_eq!(f.messages()[0].state, MessageState::Ok);
    assert_eq!(f.texts(), ["readable"]);
}

#[test]
fn an_update_for_a_message_not_stored_adds_nothing() {
    let f = fixture();
    f.commit(vec![
        Change::Message(message(5, "five")),
        Change::MessageUpdated(message(1, "one")),
        Change::MessageUpdated(RemoteMessage {
            revision: 1,
            ..message(5, "five!")
        }),
    ]);
    assert_eq!(f.texts(), ["five!"]);
}

#[test]
fn messages_without_ids_are_kept_in_the_order_they_came() {
    let f = fixture();
    let plain = |text| Change::Message(RemoteMessage::new("room", 1, 1000, Content::text(text)));
    f.commit(vec![plain("same"), plain("same"), plain("other")]);
    assert_eq!(f.texts(), ["other", "same", "same"]);
}

#[test]
fn one_id_in_two_scopes_is_two_messages() {
    let f = fixture();
    let in_scope = |scope: &str, text| {
        Change::Message(RemoteMessage {
            refs: vec![RemoteRef::new(scope, "1")],
            ..message(1, text)
        })
    };
    f.commit(vec![in_scope("", "private"), in_scope("c7", "channel")]);
    f.commit(vec![Change::Deleted(vec![RemoteRef::new("c7", "1")])]);
    assert_eq!(f.texts(), ["private"]);
}

#[test]
fn only_new_messages_from_others_are_unread() {
    let f = fixture();
    f.commit(vec![
        Change::Read {
            conversation: "room".into(),
            reader: None,
            position: 2,
        },
        Change::Message(message(1, "read")),
        Change::Message(message(3, "new")),
        Change::Message(message(4, "newer")),
        Change::Message(RemoteMessage {
            outgoing: true,
            ..message(5, "mine")
        }),
    ]);
    assert_eq!(f.room().unread, 2);
    // An older one is history.
    f.commit(vec![Change::Message(message(2, "older"))]);
    assert_eq!(f.room().unread, 2);
    f.commit(vec![Change::Deleted(vec![target(4)])]);
    assert_eq!(f.room().unread, 1);
    let read = |position| Change::Read {
        conversation: "room".into(),
        reader: None,
        position,
    };
    f.commit(vec![read(5)]);
    assert_eq!(f.room().unread, 0);
    // Another device reporting late doesn't make them unread again.
    f.commit(vec![read(1)]);
    assert_eq!(f.room().unread, 0);
}

#[test]
fn a_conversation_only_mentioned_is_not_added() {
    let f = fixture();
    let patch = |title: &str| {
        Change::ConversationUpdated(ConversationPatch {
            title: Some(title.into()),
            ..ConversationPatch::new("room")
        })
    };
    f.commit(vec![patch("Elsewhere")]);
    assert!(f.store.conversations(false).unwrap().is_empty());
    f.commit(vec![Change::Message(message(1, "hi")), patch("Garden")]);
    assert_eq!(f.room().title, "Garden");
}

#[test]
fn a_direct_conversation_is_named_after_the_other_person() {
    let f = fixture();
    f.commit(vec![
        Change::Message(message(1, "hi")),
        Change::Actor(ActorPatch {
            name: Some("Grace".into()),
            ..ActorPatch::new("room")
        }),
    ]);
    assert_eq!(f.room().title, "Grace");
    assert_eq!(
        f.store.search("hi", None, 1).unwrap()[0].conversation_title,
        "Grace"
    );
}

#[test]
fn a_confirmed_delete_or_read_shows_without_waiting_for_syncing() {
    let f = fixture();
    f.commit(vec![
        Change::Message(message(1, "one")),
        Change::Message(message(2, "two")),
    ]);
    for command in [
        Command::Delete {
            conversation: "room".into(),
            targets: vec![target(1)],
            for_everyone: true,
        },
        Command::MarkRead {
            conversation: "room".into(),
            position: 2,
        },
    ] {
        f.store.enqueue(command, 0).unwrap();
        let entry = f.store.next_send(0).unwrap().unwrap();
        let done = crate::chat::Outcome::Confirmed(Default::default());
        f.store.finish_send(entry.id, &done, 0).unwrap();
    }
    assert_eq!(f.texts(), ["two"]);
    assert_eq!(f.room().unread, 0);
}

#[test]
fn a_patch_leaves_what_it_does_not_mention() {
    let f = fixture();
    f.commit(vec![
        Change::Conversation(ConversationPatch {
            kind: Some(ConversationKind::Group),
            title: Some("Garden".into()),
            capabilities: Some(Capabilities {
                send: true,
                ..Capabilities::default()
            }),
            ..ConversationPatch::new("room")
        }),
        Change::Conversation(ConversationPatch {
            pinned: Some(true),
            ..ConversationPatch::new("room")
        }),
    ]);
    let room = f.room();
    assert_eq!((room.kind, room.pinned), (ConversationKind::Group, true));
    assert_eq!(room.title, "Garden");
    assert!(room.capabilities.send && !room.capabilities.react);
}

#[test]
fn counts_from_the_service_win_over_known_reactions() {
    let f = fixture();
    f.commit(vec![
        Change::Actor(ActorPatch {
            is_self: Some(true),
            ..ActorPatch::new("me")
        }),
        Change::Message(message(1, "hi")),
        Change::Reacted {
            target: target(1),
            actor: "me".into(),
            key: "👍".into(),
            added: true,
        },
    ]);
    let total = |count, mine| ReactionTotal {
        key: "👍".into(),
        count,
        mine,
    };
    assert_eq!(f.messages()[0].reactions, [total(1, true)]);
    f.commit(vec![Change::ReactionTotals {
        target: target(1),
        totals: vec![total(40, true)],
        mine_known: true,
    }]);
    assert_eq!(f.messages()[0].reactions, [total(40, true)]);
    // Counts that don't say whose they are keep what is known about ours.
    f.commit(vec![Change::ReactionTotals {
        target: target(1),
        totals: vec![total(41, false)],
        mine_known: false,
    }]);
    assert_eq!(f.messages()[0].reactions, [total(41, true)]);
}

#[test]
fn expired_messages_go_and_stay_gone() {
    let f = fixture();
    let fleeting = Change::Message(RemoteMessage {
        expires_at: Some(500),
        ..message(1, "fleeting")
    });
    f.commit(vec![fleeting.clone(), Change::Message(message(2, "stays"))]);
    assert_eq!(f.store.remove_expired(499).unwrap(), 0);
    assert_eq!(f.store.remove_expired(500).unwrap(), 1);
    f.commit(vec![fleeting]);
    assert_eq!(f.texts(), ["stays"]);
    assert!(f.store.search("fleeting", None, 10).unwrap().is_empty());
}

#[test]
fn a_message_that_disappears_once_read_starts_when_it_is() {
    let f = fixture();
    let fleeting = Change::Message(RemoteMessage {
        expires_after: Some(1000),
        ..message(1, "read me first")
    });
    f.commit(vec![fleeting.clone()]);
    assert_eq!(f.store.remove_expired(i64::MAX).unwrap(), 0);
    let now = crate::chat::runtime::now_ms();
    f.commit(vec![Change::Read {
        conversation: "room".into(),
        reader: None,
        position: 1,
    }]);
    // Hearing of the message again doesn't start it over.
    f.commit(vec![fleeting]);
    assert_eq!(f.store.remove_expired(now + 500).unwrap(), 0);
    assert_eq!(f.store.remove_expired(now + 60_000).unwrap(), 1);
}

#[test]
fn a_message_answers_to_every_name_it_is_given() {
    let f = fixture();
    let named = |name| Change::AlsoNamed {
        target: target(1),
        name: target(name),
    };
    let react = |to, key: Option<&str>| Change::ReactionSet {
        target: target(to),
        actor: "alice".into(),
        key: key.map(str::to_string),
    };
    // Even when all of it comes first.
    f.commit(vec![react(7, Some("👍")), named(7)]);
    f.commit(vec![Change::Message(message(1, "one"))]);
    assert_eq!(f.messages()[0].reactions[0].key, "👍");
    f.commit(vec![named(8), react(8, Some("❤️"))]);
    let reactions = f.messages()[0].reactions.clone();
    assert_eq!((reactions.len(), reactions[0].key.as_str()), (1, "❤️"));
    f.commit(vec![react(1, None)]);
    assert_eq!(f.messages()[0].reactions, []);
    f.commit(vec![Change::Deleted(vec![target(8)])]);
    assert!(f.messages().is_empty());
}

#[test]
fn a_confirmation_can_bring_changes_of_its_own() {
    let f = fixture();
    f.commit(vec![Change::Message(message(1, "one"))]);
    let edit = Command::Edit {
        conversation: "room".into(),
        target: target(1),
        content: Content::text("uno"),
    };
    f.store.enqueue(edit, 0).unwrap();
    let entry = f.store.next_send(0).unwrap().unwrap();
    let receipt = Receipt {
        changes: vec![Change::Edited {
            target: target(1),
            revision: 1,
            content: Content::text("uno"),
        }],
        ..Receipt::default()
    };
    f.store
        .finish_send(entry.id, &Outcome::Confirmed(receipt), 0)
        .unwrap();
    assert_eq!(f.texts(), ["uno"]);
    assert!(f.store.outbox().unwrap().is_empty());
}

#[test]
fn unread_messages_are_listed_up_to_a_position() {
    let f = fixture();
    let ours = RemoteMessage {
        outgoing: true,
        ..message(3, "three")
    };
    f.commit(vec![
        Change::Message(message(1, "one")),
        Change::Message(message(2, "two")),
        Change::Message(ours),
        Change::Message(message(4, "four")),
        Change::Read {
            conversation: "room".into(),
            reader: None,
            position: 1,
        },
    ]);
    let refs = |position, unread| f.store.refs_until("room", position, unread).unwrap();
    assert_eq!(refs(3, true), [target(2)]);
    assert_eq!(refs(4, true), [target(2), target(4)]);
    assert_eq!(refs(2, false), [target(1), target(2)]);
    let found = f.store.find_message(&target(4)).unwrap().unwrap();
    assert_eq!((found.conversation.as_str(), found.position), ("room", 4));
}

#[test]
fn a_conversation_can_be_in_several_containers() {
    let f = fixture();
    let container = |id: &str, conversations: &[&str]| {
        Change::Container(Container {
            remote_id: id.into(),
            kind: "folder".into(),
            title: id.into(),
            conversations: conversations.iter().map(|id| id.to_string()).collect(),
        })
    };
    f.commit(vec![
        container("work", &["room", "lobby"]),
        container("pinned", &["room"]),
    ]);
    f.commit(vec![
        container("work", &["lobby"]),
        Change::ContainerRemoved("pinned".into()),
    ]);
    let members: i64 = f
        .store
        .conn()
        .query_row("SELECT count(*) FROM container_members", [], |r| r.get(0))
        .unwrap();
    assert_eq!(members, 1);
    assert_eq!(f.store.conversations(false).unwrap().len(), 2);
}

#[test]
fn a_page_ends_where_the_next_begins() {
    let f = fixture();
    // Two share a position, as services that order by time allow.
    let at = |id, position| {
        Change::Message(RemoteMessage {
            position,
            ..message(id, &id.to_string())
        })
    };
    f.commit(vec![at(1, 1), at(2, 2), at(3, 2), at(4, 3)]);
    let room = f.room().id;
    let mut seen = Vec::new();
    let mut before = None;
    loop {
        let page = f.store.timeline(room, before, 1).unwrap();
        let Some(last) = page.last() else { break };
        before = Some(TimelineCursor {
            position: last.position,
            id: last.id,
        });
        seen.extend(page.into_iter().map(|message| message.content.text));
    }
    assert_eq!(seen, ["4", "3", "2", "1"]);
}

#[test]
fn the_synced_copy_of_a_send_joins_the_one_on_screen() {
    let f = fixture();
    f.commit(vec![Change::Message(message(1, "hi"))]);
    let command = Command::Send {
        conversation: "room".into(),
        content: Content::text("mine"),
        reply_to: Some(target(1)),
        thread: None,
    };
    let local = f.store.enqueue(command, 5000).unwrap().unwrap();
    let pending = &f.messages()[0];
    assert_eq!((pending.id, pending.state), (local, MessageState::Pending));

    // Syncing brings it without saying it is ours, then the answer arrives.
    let entry = f.store.next_send(5000).unwrap().unwrap();
    f.commit(vec![Change::Message(RemoteMessage {
        outgoing: true,
        ..message(2, "mine")
    })]);
    assert_eq!(f.messages().len(), 3);
    let receipt = crate::chat::adapter::Receipt::from(vec![target(2)]);
    f.store
        .finish_send(entry.id, &crate::chat::Outcome::Confirmed(receipt), 5000)
        .unwrap();
    let messages = f.messages();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].id, local);
    assert_eq!(messages[0].position, 2);
    assert_eq!(messages[0].state, MessageState::Ok);
    assert!(f.store.outbox().unwrap().is_empty());
}

#[test]
fn sends_in_one_conversation_wait_for_each_other() {
    let f = fixture();
    f.commit(vec![
        Change::Message(message(1, "hi")),
        Change::Conversation(ConversationPatch::new("lobby")),
    ]);
    let send = |conversation: &str, text: &str| {
        let command = Command::Send {
            conversation: conversation.into(),
            content: Content::text(text),
            reply_to: None,
            thread: None,
        };
        f.store.enqueue(command, 0).unwrap();
    };
    send("room", "first");
    send("room", "second");
    send("lobby", "elsewhere");
    let first = f.store.next_send(0).unwrap().unwrap();
    f.store
        .finish_send(first.id, &crate::chat::Outcome::RetryAfter(100), 0)
        .unwrap();
    // The first is waiting, so the second is held back; the lobby isn't.
    let next = f.store.next_send(50).unwrap().unwrap();
    assert_eq!(next.command.conversation(), "lobby");
    assert_eq!(f.store.next_send(100).unwrap().unwrap().id, first.id);
}

#[test]
fn only_the_last_read_position_is_sent() {
    let f = fixture();
    f.commit(vec![Change::Message(message(1, "hi"))]);
    for position in [1, 2, 3] {
        let command = Command::MarkRead {
            conversation: "room".into(),
            position,
        };
        f.store.enqueue(command, 0).unwrap();
    }
    let outbox = f.store.outbox().unwrap();
    assert_eq!(outbox.len(), 1);
    assert!(matches!(
        outbox[0].command,
        Command::MarkRead { position: 3, .. }
    ));
}

#[test]
fn failed_jobs_are_put_off_for_longer_each_time() {
    let f = fixture();
    let job = RecoveryJob {
        key: "room".into(),
        payload: vec![1],
    };
    let batch = ChangeBatch {
        jobs: vec![job.clone()],
        ..ChangeBatch::default()
    };
    f.store.commit(f.generation, batch).unwrap();
    assert_eq!(f.store.next_job(0).unwrap(), Some(job));
    f.store.delay_job("room", 0).unwrap();
    assert_eq!(f.store.next_job(59_999).unwrap(), None);
    assert_eq!(f.store.next_job_at().unwrap(), Some(60_000));
    f.store.delay_job("room", 0).unwrap();
    assert_eq!(f.store.next_job_at().unwrap(), Some(120_000));
    for _ in 0..80 {
        f.store.delay_job("room", 0).unwrap();
    }
    assert_eq!(f.store.next_job_at().unwrap(), Some(86_400_000));
}

#[test]
fn search_finds_words_of_any_length_and_script() {
    let f = fixture();
    f.commit(vec![
        Change::Message(message(1, "Meet at the harbor café")),
        Change::Message(message(2, "明日の会議は三時から")),
        Change::Message(message(3, "ОК, Да")),
        Change::Message(message(4, "50% \"off\" at the harbor")),
    ]);
    let find = |query: &str| -> Vec<i64> {
        f.store
            .search(query, None, 10)
            .unwrap()
            .into_iter()
            .map(|hit| hit.date / 1000)
            .collect()
    };
    assert_eq!(find("harbor"), [4, 1]);
    assert_eq!(find("HARBOR café"), [1]);
    assert_eq!(find("会議"), [2]);
    assert_eq!(find("会議は三"), [2]);
    assert_eq!(find("да"), [3]);
    assert_eq!(find("harbor at"), [4, 1]);
    assert_eq!(find("\"off\""), [4]);
    assert!(find("harbor OR zebra").is_empty());
    assert!(find("  ").is_empty());
}

#[tokio::test]
async fn pages_across_accounts_neither_skip_nor_repeat() {
    let (a, b) = (fixture(), fixture());
    for (f, dates) in [(&a, [1, 3, 3, 5]), (&b, [2, 3, 3, 4])] {
        f.commit(
            dates
                .iter()
                .enumerate()
                .map(|(i, date)| {
                    Change::Message(RemoteMessage {
                        date: *date,
                        ..message(i as i64 + 1, "hello")
                    })
                })
                .collect(),
        );
    }
    let accounts = [
        ("a".to_string(), a.store.clone()),
        ("b".to_string(), b.store.clone()),
    ];
    let all = search(&accounts, "hello", None, 100).await.unwrap();
    let dates: Vec<_> = all.iter().map(|hit| hit.row.date).collect();
    assert_eq!(dates, [5, 4, 3, 3, 3, 3, 2, 1]);
    for size in 1..=8 {
        let mut paged = Vec::new();
        let mut after = None;
        loop {
            let page = search(&accounts, "hello", after.as_ref(), size)
                .await
                .unwrap();
            let Some(last) = page.last() else { break };
            after = Some(last.cursor());
            paged.extend(page);
        }
        assert_eq!(paged, all, "in pages of {size}");
    }
}

/// A queue can hand over a message after this account has already answered,
/// and history can bring an old one: only the first is news.
#[test]
fn a_message_just_delivered_is_unread_even_behind_a_newer_one() {
    let f = fixture();
    let ours = RemoteMessage {
        outgoing: true,
        ..message(5, "ours")
    };
    f.commit(vec![Change::Message(ours)]);
    f.commit(vec![Change::Message(message(3, "history"))]);
    assert_eq!(f.room().unread, 0);
    let live = |id| {
        Change::Message(RemoteMessage {
            live: true,
            ..message(id, "news")
        })
    };
    f.commit(vec![live(4)]);
    f.commit(vec![live(4)]);
    assert_eq!(f.room().unread, 1);
    f.commit(vec![Change::Read {
        conversation: "room".into(),
        reader: None,
        position: 5,
    }]);
    assert_eq!(f.room().unread, 0);
    f.commit(vec![live(2)]);
    assert_eq!(f.room().unread, 0);
}

fn say(text: &str) -> Command {
    Command::Send {
        conversation: "room".into(),
        content: Content::text(text),
        reply_to: None,
        thread: None,
    }
}

/// Syncing can bring a sent message before the answer to the send, and the
/// next one can be queued in between.
#[test]
fn a_late_answer_is_not_taken_for_a_later_send() {
    let f = fixture();
    f.commit(vec![Change::Message(message(1, "hi"))]);
    f.store.enqueue(say("first"), 0).unwrap();
    let first = f.store.next_send(0).unwrap().unwrap();
    f.commit(vec![Change::Message(RemoteMessage {
        outgoing: true,
        txn: Some(first.txn.clone()),
        ..message(2, "first")
    })]);
    let second = f.store.enqueue(say("second"), 0).unwrap().unwrap();
    let receipt = Receipt::from(vec![target(2)]);
    f.store
        .finish_send(first.id, &Outcome::Confirmed(receipt), 0)
        .unwrap();
    let left = f.store.outbox().unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].message_id, Some(second));
    assert_eq!(f.texts(), ["second", "first", "hi"]);
}

#[test]
fn a_removed_messages_id_is_not_given_out_again() {
    let f = fixture();
    f.commit(vec![Change::Message(message(1, "gone soon"))]);
    let gone = f.messages()[0].id;
    f.commit(vec![Change::Deleted(vec![target(1)])]);
    f.commit(vec![Change::Message(message(2, "next"))]);
    assert_ne!(f.messages()[0].id, gone);
}

/// People come before the first message with them.
#[test]
fn what_a_new_conversation_allows_is_known_from_the_person() {
    let f = fixture();
    let allowed = Change::ConversationUpdated(ConversationPatch {
        capabilities: Some(Capabilities {
            send: true,
            ..Capabilities::default()
        }),
        ..ConversationPatch::new("room")
    });
    f.commit(vec![Change::Actor(ActorPatch::new("room")), allowed]);
    assert!(f.store.conversations(false).unwrap().is_empty());
    f.commit(vec![Change::Message(message(1, "hi"))]);
    assert!(f.room().capabilities.send);
}

#[test]
fn an_update_that_comes_before_its_message_is_not_lost() {
    let f = fixture();
    let version = |id, revision, text: &str| RemoteMessage {
        revision,
        ..message(id, text)
    };
    f.commit(vec![
        Change::MessageUpdated(version(1, 1, "draft two")),
        Change::MessageUpdated(version(1, 2, "draft three")),
    ]);
    let kept: i64 = f
        .store
        .conn()
        .query_row("SELECT count(*) FROM early_changes", [], |row| row.get(0))
        .unwrap();
    assert_eq!(kept, 1);
    f.commit(vec![Change::Message(message(1, "draft one"))]);
    assert_eq!(f.texts(), ["draft three"]);

    // The same for a send edited elsewhere before its answer is here.
    f.store.enqueue(say("mine"), 0).unwrap();
    let entry = f.store.next_send(0).unwrap().unwrap();
    f.commit(vec![Change::MessageUpdated(version(2, 1, "mine, edited"))]);
    let receipt = Receipt {
        position: Some(2),
        ..Receipt::from(vec![target(2)])
    };
    f.store
        .finish_send(entry.id, &Outcome::Confirmed(receipt), 0)
        .unwrap();
    assert_eq!(f.texts(), ["mine, edited", "draft three"]);
}

/// While others' messages are still on their way.
#[test]
fn an_answered_send_does_not_count_as_having_received_what_came_before() {
    let f = fixture();
    f.commit(vec![
        Change::Message(message(1, "hi")),
        Change::Read {
            conversation: "room".into(),
            reader: None,
            position: 1,
        },
    ]);
    f.store.enqueue(say("mine"), 0).unwrap();
    let entry = f.store.next_send(0).unwrap().unwrap();
    let receipt = Receipt {
        position: Some(3),
        ..Receipt::from(vec![target(3)])
    };
    f.store
        .finish_send(entry.id, &Outcome::Confirmed(receipt), 0)
        .unwrap();
    assert_eq!(f.store.synced_position("room").unwrap(), Some(1));
    assert_eq!(f.store.newest_position("room").unwrap(), Some(3));
    f.commit(vec![Change::Message(message(2, "news"))]);
    assert_eq!(f.room().unread, 1);
    f.commit(vec![Change::Message(RemoteMessage {
        outgoing: true,
        ..message(3, "mine")
    })]);
    assert_eq!(f.store.synced_position("room").unwrap(), Some(3));
}

#[test]
fn a_refused_edit_is_told_with_its_text() {
    let f = fixture();
    f.commit(vec![Change::Message(message(1, "one"))]);
    let mut events = f.store.subscribe();
    let edit = Command::Edit {
        conversation: "room".into(),
        target: target(1),
        content: Content::text("uno"),
    };
    f.store.enqueue(edit, 0).unwrap();
    let entry = f.store.next_send(0).unwrap().unwrap();
    f.store
        .finish_send(entry.id, &Outcome::Rejected("too late".into()), 0)
        .unwrap();
    assert!(f.store.outbox().unwrap().is_empty());
    let told = std::iter::from_fn(|| events.try_recv().ok())
        .find(|event| matches!(event, ChatEvent::Refused { .. }));
    let refused = ChatEvent::Refused {
        conversation: f.room().id,
        text: "uno".into(),
        reason: "too late".into(),
    };
    assert_eq!(told, Some(refused));
}

/// A chat list read a moment ago, stored after what came since.
#[test]
fn an_older_unread_count_does_not_hide_what_came_since() {
    let f = fixture();
    let snapshot = |count, read, until| Change::Unread {
        conversation: "room".into(),
        count,
        read,
        until: Some(until),
    };
    let read = |position| Change::Read {
        conversation: "room".into(),
        reader: None,
        position,
    };
    f.commit(vec![Change::Message(message(10, "ten")), read(8)]);
    f.commit(vec![Change::Message(message(11, "eleven"))]);
    // Nine and ten were unread then, and nine isn't stored.
    f.commit(vec![snapshot(2, 8, 10)]);
    assert_eq!(f.room().unread, 3);
    f.commit(vec![read(10)]);
    // Nor does it make anything of the count that came with a later one.
    f.commit(vec![Change::Conversation(ConversationPatch {
        unread: Some(4),
        ..ConversationPatch::new("room")
    })]);
    f.commit(vec![snapshot(2, 8, 10)]);
    assert_eq!(f.room().unread, 4);
    // Nor a mark-read from before it that went out late.
    f.commit(vec![read(9), read(10)]);
    assert_eq!(f.room().unread, 4);
}

/// Read on a phone, then a message, which the chat list brought first.
#[test]
fn a_late_read_update_leaves_a_newer_message_unread() {
    let f = fixture();
    let unread = |count, read, until| Change::Unread {
        conversation: "room".into(),
        count,
        read,
        until,
    };
    f.commit(vec![
        Change::Message(message(101, "new")),
        unread(1, 100, Some(101)),
    ]);
    f.commit(vec![unread(0, 100, None)]);
    assert_eq!(f.room().unread, 1);
    f.commit(vec![unread(5, 90, None)]);
    assert_eq!(f.room().unread, 1);
    // Only the newest of three is stored.
    f.commit(vec![unread(3, 100, Some(101)), unread(0, 100, None)]);
    assert_eq!(f.room().unread, 3);
    f.commit(vec![unread(3, 101, None)]);
    assert_eq!(f.room().unread, 3);
    f.commit(vec![unread(0, 104, None)]);
    assert_eq!(f.room().unread, 0);
}

#[test]
fn a_message_found_does_not_give_its_spoiler_away() {
    let f = fixture();
    let mut hidden = message(1, "The winner is Alice");
    hidden.content.entities = vec![Entity {
        start: 14,
        end: 19,
        kind: EntityKind::Spoiler,
    }];
    f.commit(vec![Change::Message(hidden)]);
    let hits = f.store.search("winner", None, 10).unwrap();
    assert_eq!(hits[0].text, "The winner is ▒▒▒▒▒");
}
