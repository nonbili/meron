use super::*;
use crate::chat::adapter::{ChangeBatch, Offers, Outcome, Receipt};
use crate::chat::model::*;
use crate::chat::runtime::now_ms;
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
fn late_messages_are_news_only_where_messages_come_late() {
    const MINUTE: i64 = 60_000;
    let now = now_ms();
    // Added yesterday morning, as far as `late` knows.
    let announced = |late: bool, minutes_ago: i64| {
        let f = fixture();
        if late {
            let added = (now - 30 * 60 * MINUTE).to_string();
            f.store.set_meta(super::LATE_SINCE, &added).unwrap();
            f.store.announce_late().unwrap();
        }
        let mut events = f.store.subscribe();
        let sent = RemoteMessage {
            date: now - minutes_ago * MINUTE,
            ..message(1, "hello")
        };
        f.commit(vec![Change::Message(sent)]);
        std::iter::from_fn(|| events.try_recv().ok())
            .any(|event| matches!(event, ChatEvent::Arrived(_)))
    };
    assert!(announced(false, 5) && announced(true, 5));
    // A phone that looks every quarter of an hour, or was asleep all night.
    assert!(!announced(false, 15) && announced(true, 15));
    assert!(announced(true, 9 * 60));
    assert!(!announced(true, 25 * 60));

    // What an account had when it was added is no news.
    let f = fixture();
    f.store.announce_late().unwrap();
    let mut events = f.store.subscribe();
    let sent = RemoteMessage {
        date: now - 15 * MINUTE,
        ..message(1, "hello")
    };
    f.commit(vec![Change::Message(sent)]);
    let arrived = std::iter::from_fn(|| events.try_recv().ok());
    assert_eq!(
        arrived
            .filter(|event| matches!(event, ChatEvent::Arrived(_)))
            .count(),
        0
    );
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

#[test]
fn search_in_a_conversation_finds_only_its_messages() {
    let f = fixture();
    f.commit(vec![
        Change::Message(message(1, "tea at the harbor")),
        Change::Message(message(2, "nothing here")),
        Change::Message(message(3, "more tea at the harbor")),
    ]);
    let all = f.store.search("harbor", None, 10).unwrap();
    let here = all[0].conversation_id;
    // Words that the index finds, that it doesn't, and both.
    for query in ["harbor", "te", "harbor at"] {
        let found = f.store.search_in(here, query, 10).unwrap();
        assert_eq!(found, all, "{query}");
        assert!(f.store.search_in(here + 1, query, 10).unwrap().is_empty());
    }
    assert_eq!(f.store.search_in(here, "harbor", 1).unwrap(), all[..1]);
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

/// Windows take a change as a sign that what was being typed has arrived.
#[test]
fn a_conversation_told_again_is_no_change() {
    let f = fixture();
    let titled = |title: &str| {
        vec![Change::Conversation(ConversationPatch {
            title: Some(title.into()),
            ..ConversationPatch::new("room")
        })]
    };
    f.commit(titled("Hike"));
    let mut events = f.store.subscribe();
    f.commit(titled("Hike"));
    assert!(events.try_recv().is_err());
    f.commit(titled("Long hike"));
    assert_eq!(
        events.try_recv().ok(),
        Some(ChatEvent::Changed(vec![f.room().id]))
    );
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

fn with_file(id: i64, source: &str) -> RemoteMessage {
    let mut message = message(id, "look");
    message.content.media = vec![Media {
        kind: MediaKind::File,
        source: source.into(),
        name: "../notes.TXT".into(),
        mime: "text/plain".into(),
        size: 5,
        width: 0,
        height: 0,
        duration_ms: 0,
        spoiler: false,
    }];
    message
}

fn fetch(store: &ChatStore, row: &MessageRow) -> std::path::PathBuf {
    let to = store.new_download().unwrap();
    std::fs::write(&to, "hello").unwrap();
    let media = &row.content.media[0];
    store.keep_download(row.id, media, &to).unwrap();
    store.file(row.id, media).unwrap()
}

#[test]
fn a_message_takes_its_files_along() {
    let f = fixture();
    f.commit(vec![
        Change::Message(with_file(1, "one")),
        Change::Message(with_file(2, "two")),
        Change::Message(with_file(3, "three")),
    ]);
    let rows = f.messages();
    let files: Vec<_> = rows.iter().map(|row| fetch(&f.store, row)).collect();
    let folder = f.dir.join("files");
    assert!(files.iter().all(|file| file.parent() == Some(&*folder)));
    assert!(files.iter().all(|file| file.extension().unwrap() == "txt"));

    f.commit(vec![Change::Deleted(vec![target(3)])]);
    assert_eq!(
        files.iter().map(|file| file.exists()).collect::<Vec<_>>(),
        [false, true, true]
    );
    // One that was being fetched meanwhile has nowhere to go.
    let to = f.store.new_download().unwrap();
    std::fs::write(&to, "hello").unwrap();
    f.store
        .keep_download(rows[0].id, &rows[0].content.media[0], &to)
        .unwrap_err();

    std::fs::write(f.store.new_download().unwrap(), "half").unwrap();
    std::fs::write(folder.join("999.abc.txt"), "left over").unwrap();
    f.store.sweep_files().unwrap();
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
}

/// Syncing can store a message that is still being sent as another.
#[test]
fn a_sent_file_stays_with_a_message_stored_twice() {
    let f = fixture();
    f.commit(vec![Change::Message(message(1, "hi"))]);
    let picked = f.dir.join("notes.txt");
    std::fs::write(&picked, "hello").unwrap();
    let media = f.store.import_file(&picked, "notes.txt", "text/plain");
    let command = Command::Send {
        conversation: "room".into(),
        content: Content {
            media: vec![media.unwrap()],
            ..Content::default()
        },
        reply_to: None,
        thread: None,
    };
    let id = f.store.enqueue(command, 0).unwrap().unwrap();
    f.commit(vec![Change::Message(with_file(2, "there"))]);
    let entry = f.store.outbox().unwrap().remove(0);
    let receipt = Receipt::from(vec![target(2)]);
    f.store
        .finish_send(entry.id, &Outcome::Confirmed(receipt), 0)
        .unwrap();
    let row = f.store.message(id).unwrap().unwrap();
    assert_eq!(row.content.media[0].source, "there");
    let file = f.store.file(id, &row.content.media[0]).unwrap();
    assert_eq!(std::fs::read(file).unwrap(), b"hello");
}

/// An edit of the words leaves the files, also when it comes first. Files that
/// make way for others go.
#[test]
fn an_edit_keeps_or_replaces_files() {
    let f = fixture();
    let words = |id: i64| Change::Edited {
        target: target(id),
        revision: 1,
        content: Content::text("look at this"),
    };
    f.commit(vec![words(1), Change::Message(with_file(1, "one"))]);
    let row = f.messages().remove(0);
    assert_eq!(row.content.text, "look at this");
    let old = fetch(&f.store, &row);

    f.commit(vec![Change::Message(RemoteMessage {
        revision: 2,
        ..with_file(1, "another")
    })]);
    assert!(!old.exists());
    // The old one was being fetched meanwhile.
    let to = f.store.new_download().unwrap();
    std::fs::write(&to, "hello").unwrap();
    f.store
        .keep_download(row.id, &row.content.media[0], &to)
        .unwrap_err();
    assert_eq!(std::fs::read_dir(f.dir.join("files")).unwrap().count(), 0);
}

/// Several files are several messages: all of them or none.
#[test]
fn messages_are_queued_together() {
    let f = fixture();
    f.commit(vec![Change::Message(message(1, "hi"))]);
    let picked = f.dir.join("notes.txt");
    std::fs::write(&picked, "hello").unwrap();
    let send = |conversation: &str| Command::Send {
        conversation: conversation.into(),
        content: Content {
            media: vec![
                f.store
                    .import_file(&picked, "notes.txt", "text/plain")
                    .unwrap(),
            ],
            ..Content::default()
        },
        reply_to: None,
        thread: None,
    };
    let commands = vec![send("room"), send("nowhere")];
    f.store.enqueue_all(commands, 0).unwrap_err();
    assert_eq!(f.messages().len(), 1);
    assert!(f.store.outbox().unwrap().is_empty());
    assert_eq!(std::fs::read_dir(f.dir.join("files")).unwrap().count(), 0);
    let ids = f.store.enqueue_all(vec![send("room"), send("room")], 0);
    assert_eq!(ids.unwrap().len(), 2);
}

/// The answer to a send says nothing about messages that came before it.
#[test]
fn a_message_from_before_a_send_still_counts() {
    let f = fixture();
    f.commit(vec![Change::Message(message(1, "hi"))]);
    let command = Command::Send {
        conversation: "room".into(),
        content: Content::text("ok"),
        reply_to: None,
        thread: None,
    };
    let id = f.store.enqueue(command, 0).unwrap().unwrap();
    let entry = f.store.outbox().unwrap().remove(0);
    let receipt = Receipt {
        position: Some(3),
        changes: vec![Change::MessageUpdated(RemoteMessage {
            outgoing: true,
            ..with_file(3, "there")
        })],
        ..Receipt::from(vec![target(3)])
    };
    f.store
        .finish_send(entry.id, &Outcome::Confirmed(receipt), 0)
        .unwrap();
    let row = f.store.message(id).unwrap().unwrap();
    assert_eq!(row.content.media.len(), 1);
    let unread = || f.store.conversations(false).unwrap()[0].unread;
    let before = unread();
    f.commit(vec![Change::Message(message(2, "are you there?"))]);
    assert_eq!(unread(), before + 1);
}

#[test]
fn windows_hear_of_the_users_new_name() {
    let fixture = fixture();
    let mut events = fixture.store.subscribe();
    let mut told = |id: &str, is_self, name: Option<&str>| {
        fixture.commit(vec![Change::Actor(ActorPatch {
            name: name.map(Into::into),
            is_self,
            ..ActorPatch::new(id)
        })]);
        std::iter::from_fn(|| events.try_recv().ok())
            .any(|event| matches!(event, ChatEvent::Status))
    };
    assert!(told("me", Some(true), Some("Ada")));
    assert!(!told("me", None, Some("Ada")));
    assert!(!told("me", Some(true), None));
    assert!(told("me", None, Some("Ada L")));
    assert!(!told("grace", None, Some("Grace")));
}

#[test]
fn an_account_counts_the_unread_messages_of_its_chats() {
    let fixture = fixture();
    let said = |id: i64, chat: &str| {
        Change::Message(RemoteMessage {
            conversation: chat.into(),
            ..message(id, "hello")
        })
    };
    let count = || fixture.store.unread_messages().unwrap();
    assert_eq!(count(), 0);
    fixture.commit((1..=4).map(|id| said(id, "room")).collect());
    fixture.commit(vec![said(5, "garden"), said(6, "garden")]);
    assert_eq!(count(), 6);
    let garden = |muted_until, archived| {
        Change::Conversation(ConversationPatch {
            muted_until: Some(muted_until),
            archived: Some(archived),
            ..ConversationPatch::new("garden")
        })
    };
    fixture.commit(vec![garden(i64::MAX, false)]);
    assert_eq!(count(), 4);
    fixture.commit(vec![garden(0, true)]);
    assert_eq!(count(), 4);
    fixture.commit(vec![garden(0, false)]);
    assert_eq!(count(), 6);
}

#[test]
fn an_invitation_goes_once_it_is_answered() {
    let fixture = fixture();
    let invited = |by: &str| {
        Change::Conversation(ConversationPatch {
            invited_by: Some(by.into()),
            joined: Some(by.is_empty()),
            ..ConversationPatch::new("room")
        })
    };
    let ended = || Change::InvitationEnded("room".into());
    fixture.commit(vec![invited("grace")]);
    // Nobody has said what they are called.
    assert_eq!(fixture.room().invited_by.as_deref(), Some("grace"));
    assert_eq!(fixture.store.unread_messages().unwrap(), 1);
    fixture.commit(vec![ended()]);
    assert!(fixture.store.conversations(false).unwrap().is_empty());
    fixture.commit(vec![ended()]);
    // A window may still have it, and mean this one.
    let old = fixture.store.conversation_id("room").unwrap().unwrap();
    assert!(fixture.store.conversation(old).unwrap().is_none());
    fixture.commit(vec![Change::Conversation(ConversationPatch::new("other"))]);
    assert_ne!(fixture.room().id, old);
    fixture.commit(vec![Change::InvitationEnded("other".into())]);

    fixture.commit(vec![
        invited("grace"),
        invited(""),
        Change::Message(message(1, "hi")),
    ]);
    assert_eq!(fixture.room().invited_by, None);
    // Invited back to one that was left.
    fixture.commit(vec![invited("grace")]);
    fixture.commit(vec![ended()]);
    assert_eq!(fixture.texts(), ["hi"]);
    assert_eq!(fixture.room().invited_by, None);
}

#[test]
fn a_thread_is_a_part_of_its_conversation() {
    let fixture = fixture();
    let within = |id: i64, text: &str| {
        Change::Message(RemoteMessage {
            thread: Some("1".into()),
            ..message(id, text)
        })
    };
    let conversation = Change::Conversation(ConversationPatch::new("room"));
    fixture.commit(vec![
        conversation,
        Change::Message(message(1, "root")),
        Change::Message(message(2, "other")),
        within(3, "one"),
        within(4, "two"),
    ]);
    let room = fixture.room().id;
    let texts = |thread: &str, before, limit| -> Vec<String> {
        let rows = fixture.store.timeline_of(room, thread, before, limit);
        rows.unwrap()
            .into_iter()
            .map(|row| row.content.text)
            .collect()
    };
    assert_eq!(texts("1", None, 10), ["two", "one", "root"]);
    assert_eq!(texts("", None, 10), ["two", "one", "other", "root"]);
    let newest = fixture
        .store
        .timeline_of(room, "1", None, 1)
        .unwrap()
        .remove(0);
    let before = TimelineCursor {
        position: newest.position,
        id: newest.id,
    };
    assert_eq!(texts("1", Some(before), 10), ["one", "root"]);
    assert_eq!(fixture.store.thread_size(room, "1").unwrap(), 2);
    // Most messages are in none.
    assert_eq!(fixture.store.thread_size(room, "").unwrap(), 0);
}

#[test]
fn a_chat_that_was_left_comes_back_with_its_messages() {
    let fixture = fixture();
    fixture.commit(vec![Change::Message(message(1, "before"))]);
    assert!(fixture.store.search("before", None, 5).unwrap().len() == 1);
    let id = fixture.room().id;
    fixture.commit(vec![Change::ConversationLeft("room".into())]);
    assert_eq!(fixture.store.conversation(id).unwrap(), None);
    assert!(fixture.store.search("before", None, 5).unwrap().is_empty());
    // One that comes late is no news.
    fixture.commit(vec![Change::Message(message(2, "late"))]);
    assert_eq!(fixture.store.unread_messages().unwrap(), 0);
    let late = fixture.store.message_id(&message(2, "").refs[0]).unwrap();
    assert!(!fixture.store.is_news(late.unwrap()).unwrap());
    let patch = |joined| ConversationPatch {
        joined: Some(joined),
        ..ConversationPatch::new("room")
    };
    fixture.commit(vec![Change::ConversationUpdated(patch(false))]);
    assert_eq!(fixture.store.conversation(id).unwrap(), None);
    fixture.commit(vec![Change::Conversation(patch(true))]);
    assert_eq!(fixture.room().id, id);
    assert_eq!(fixture.store.search("before", None, 5).unwrap().len(), 1);
}

/// Fetching takes a while, and the service may go on to say something else.
#[test]
fn a_picture_does_not_replace_what_is_said_of_a_newer_one() {
    use crate::chat::adapter::Picture;
    let f = fixture();
    let says = |source: &str| {
        f.commit(vec![Change::Picture {
            of: "grace".into(),
            source: Some(source.into()),
        }]);
    };
    let new = |id: &str| Picture::New {
        id: id.into(),
        image: vec![0xff, 0xd8, 0xff, 1],
    };
    let source = || f.store.picture_source("grace").unwrap();
    let version = |of: &str| f.store.picture_version(of).unwrap();
    says("two");
    assert!(
        f.store
            .keep_picture("grace", Some("one"), 0, new("one"))
            .unwrap()
    );
    assert_eq!(source(), (Some("two".into()), "one".into()));
    assert!(f.store.keep_picture("grace", None, 0, new("one")).unwrap());
    assert_eq!(source(), (Some("two".into()), "one".into()));
    f.store
        .keep_picture("grace", Some("two"), version("grace"), new("two"))
        .unwrap();
    assert_eq!(source(), (Some("two".into()), "two".into()));

    // It is announced wherever it shows, and still holds if the file is lost.
    f.commit(vec![Change::Message(message(1, "hello"))]);
    let room = f.room().id;
    let mut news = f.store.subscribe();
    says("three");
    let ChatEvent::Changed(chats) = news.try_recv().unwrap() else {
        panic!("no change");
    };
    assert_eq!(chats, [room]);
    let file = f.store.show_picture("grace", room, false).unwrap().unwrap();
    f.store.remove_file(&file);
    f.store.sweep_files().unwrap();
    assert_eq!(source(), (Some("three".into()), "".into()));

    // What nobody announced is good until it is asked for again.
    let keep = |version, id| {
        f.store
            .keep_picture("alan", None, version, new(id))
            .unwrap()
    };
    keep(version("alan"), "one");
    keep(version("alan"), "two");
    let asked = f.store.picture_source("alan").unwrap();
    assert_eq!(asked, (Some("two".into()), "two".into()));

    // That it is another one can be all that is said, more than once.
    let another = || {
        f.commit(vec![Change::Picture {
            of: "alan".into(),
            source: None,
        }]);
    };
    another();
    let before = version("alan");
    another();
    keep(before, "three");
    assert_eq!(f.store.picture_source("alan").unwrap().0, None);
    keep(version("alan"), "four");
    let asked = f.store.picture_source("alan").unwrap();
    assert_eq!(asked, (Some("four".into()), "four".into()));
}

/// Two edits of the same second have the same revision.
#[test]
fn changes_end_with_the_time_for_them_except_where_there_is_none() {
    let until = |edit_always, is_self| {
        let f = fixture();
        f.commit(vec![
            Change::Actor(ActorPatch {
                remote_id: "room".into(),
                name: None,
                username: None,
                is_self: Some(is_self),
                is_bot: None,
            }),
            Change::ConversationUpdated(ConversationPatch {
                kind: Some(ConversationKind::Direct),
                capabilities: Some(Capabilities {
                    edit_own: true,
                    edit_always,
                    ..Capabilities::default()
                }),
                ..ConversationPatch::new("room")
            }),
            Change::Message(message(1, "hi")),
        ]);
        let id = f.room().id;
        let page = |offers| {
            let page =
                crate::chat::view::page(&f.store, "a", id, "", "", 10, 0, offers, false).unwrap();
            (page.messages[0].edit_until, page.messages[0].delete_until)
        };
        assert_eq!(page(Offers::default()), (None, None));
        page(Offers {
            edit_for: Some(500),
            delete_for: Some(700),
            ..Offers::default()
        })
    };
    assert_eq!(until(false, false), (Some(1500), Some(1700)));
    assert_eq!(until(true, false), (None, Some(1700)));
    assert_eq!(until(false, true), (None, None));
}

#[test]
fn a_preview_does_not_outlive_the_link_it_is_of() {
    let f = fixture();
    let url = "https://example.org/pears";
    let says = |entities: Vec<Entity>| {
        let mut message = message(1, url);
        message.content.entities = entities;
        f.commit(vec![Change::Message(message)]);
    };
    let preview = || f.messages().remove(0).content.preview;
    says(Vec::new());
    let page = LinkPreview {
        title: "Pears".into(),
        ..LinkPreview::nothing(url)
    };
    let id = f.messages().remove(0).id;
    f.store.keep_preview(id, url, page.clone()).unwrap();
    says(Vec::new());
    assert_eq!(preview(), Some(page));
    says(vec![Entity {
        start: 0,
        end: url.len(),
        kind: EntityKind::Spoiler,
    }]);
    assert_eq!(preview(), None);
}

#[test]
fn a_draft_is_kept_for_its_chat_or_thread() {
    let f = fixture();
    f.commit(vec![Change::Message(message(1, "Coming?"))]);
    let (chat, answered) = (f.room().id, f.messages()[0].id);
    let draft = |text: &str, reply_to| Draft {
        text: text.into(),
        mentions: "[]".into(),
        reply_to,
    };
    let kept = |thread| f.store.draft(chat, thread).unwrap();
    f.store
        .save_draft(chat, "", &draft("Ye", Some(answered)))
        .unwrap();
    f.store
        .save_draft(chat, "", &draft("Yes", Some(answered)))
        .unwrap();
    f.store.save_draft(chat, "7", &draft("No", None)).unwrap();
    assert_eq!(kept(""), Some(draft("Yes", Some(answered))));
    assert_eq!(f.room().draft, "Yes");
    assert_eq!(kept("7"), Some(draft("No", None)));

    // The words outlive what they answer.
    f.commit(vec![Change::Deleted(vec![target(1)])]);
    assert_eq!(kept(""), Some(draft("Yes", None)));
    f.store
        .save_draft(chat, "", &draft("Yes", Some(answered)))
        .unwrap();
    assert_eq!(kept(""), Some(draft("Yes", None)));

    f.store.save_draft(chat, "", &Draft::default()).unwrap();
    assert_eq!(kept(""), None);
    assert_eq!(f.room().draft, "");
    assert_eq!(kept("7"), Some(draft("No", None)));
    // Not an error either: the chat may just have gone.
    f.store
        .save_draft(chat + 1, "", &draft("Yes", None))
        .unwrap();
}
