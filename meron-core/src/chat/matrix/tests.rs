use matrix_sdk_crypto::secret_storage::SecretStorageKey;
use matrix_sdk_crypto::store::types::BackupDecryptionKey;
use matrix_sdk_crypto::types::requests::OutgoingVerificationRequest;
use matrix_sdk_crypto::{
    OlmMachine, Sas, SasState, UserIdentity, Verification, VerificationRequest,
    VerificationRequestState,
};
use ruma::events::secret::request::SecretName;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::MatrixAdapter;
use super::crypto::Crypto;
use super::http::{Client, Internet, path};
use super::keys::Keys;
use super::room::{OURS, REACTION, WAITING, muted_rooms};
use super::test_server::*;
use crate::chat::adapter::*;
use crate::chat::conformance::{
    Account, SendFault, TestService, eventually, same_as_service, send, stored,
};
use crate::chat::model::*;
use crate::chat::runtime::{AccountRuntime, now_ms};
use crate::chat::store::{ChatEvent, ChatStore, ConversationRow, MessageRow, OutboxState};

struct Fixture {
    server: Arc<Server>,
    store: Arc<ChatStore>,
    runtime: Option<AccountRuntime>,
    account: Account,
}

/// Signed in, and running once told to.
fn signed_in(encrypted: bool) -> Fixture {
    signed_in_to(Server::new(encrypted))
}

fn signed_in_to(server: Arc<Server>) -> Fixture {
    let account = Account::new();
    let store = account.open();
    server.sign_in(&store);
    Fixture {
        server,
        store,
        runtime: None,
        account,
    }
}

async fn fixture(encrypted: bool) -> Fixture {
    let mut fixture = signed_in(encrypted);
    fixture.start().await;
    fixture
}

impl Fixture {
    async fn start(&mut self) {
        let adapter = self.server.adapter(&self.store);
        let runtime = AccountRuntime::start(self.store.clone(), adapter).await;
        self.runtime = Some(runtime.unwrap());
        eventually("the rooms are here", || self.chat(LOBBY).is_some()).await;
    }

    async fn stop(&mut self) {
        self.runtime.take().unwrap().stop().await.unwrap();
    }

    fn chat(&self, room: &str) -> Option<ConversationRow> {
        let mut all = self.store.conversations(false).unwrap();
        all.extend(self.store.conversations(true).unwrap());
        all.into_iter().find(|row| row.remote_id == room)
    }

    fn messages(&self, room: &str) -> Vec<MessageRow> {
        let chat = self.chat(room).unwrap();
        let mut messages = self.store.timeline(chat.id, None, 100).unwrap();
        messages.reverse();
        messages
    }

    fn texts(&self, room: &str) -> Vec<String> {
        let messages = self.messages(room).into_iter();
        messages.map(|message| message.content.text).collect()
    }

    async fn shows(&self, room: &str, texts: &[&str]) {
        for _ in 0..500 {
            if self.texts(room) == texts {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(self.texts(room), texts);
    }

    async fn sent(&self) {
        eventually("everything is sent", || {
            self.store.outbox().unwrap().is_empty()
        })
        .await;
    }

    fn enqueue(&self, command: Command) {
        self.store.enqueue(command, now_ms()).unwrap();
    }

    fn requests(&self, start: &str) -> Vec<(String, Value)> {
        let requests = self.server.state().requests.clone();
        let requests = requests.into_iter();
        requests
            .filter(|(what, _)| what.starts_with(start))
            .collect()
    }

    fn say(&self, room: &str, content: Value) -> RemoteRef {
        RemoteRef::new(room, self.server.alice_says(room, content))
    }
}

fn words(text: &str) -> Value {
    json!({ "msgtype": "m.text", "body": text })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rooms_are_described() {
    let fixture = signed_in(true);
    let server = fixture.server.clone();
    server.account_data("m.direct", json!({ ALICE: [ROOM] }));
    server.set(
        LOBBY,
        ALICE,
        "m.room.name",
        "",
        json!({ "name": "The lobby" }),
    );
    let powers = json!({ "users": { ALICE: 100 }, "events_default": 50 });
    server.set(LOBBY, ALICE, "m.room.power_levels", "", powers);
    server.room_data(
        LOBBY,
        "account_data",
        "m.tag",
        json!({ "tags": { "m.favourite": {} } }),
    );
    let rule = json!({ "rule_id": LOBBY, "actions": [], "enabled": true, "conditions": [
        { "kind": "event_match", "key": "room_id", "pattern": LOBBY },
    ]});
    server.account_data("m.push_rules", json!({ "global": { "override": [rule] } }));
    let mut fixture = fixture;
    fixture.start().await;

    let room = fixture.chat(ROOM).unwrap();
    assert_eq!(
        (&*room.title, room.kind),
        ("Alice", ConversationKind::Direct)
    );
    assert!(room.capabilities.send && room.capabilities.react && !room.capabilities.delete_others);
    let lobby = fixture.chat(LOBBY).unwrap();
    assert_eq!(
        (&*lobby.title, lobby.kind),
        ("The lobby", ConversationKind::Group)
    );
    assert!(!lobby.capabilities.send && lobby.pinned);
    assert!(lobby.muted_until > now_ms());

    // And again when that changes.
    server.account_data("m.push_rules", json!({ "global": {} }));
    server.account_data("m.direct", json!({}));
    server.set(
        LOBBY,
        ALICE,
        "m.room.member",
        ME,
        json!({ "membership": "leave" }),
    );
    eventually("the changes are here", || {
        let (room, lobby) = (fixture.chat(ROOM).unwrap(), fixture.chat(LOBBY).unwrap());
        room.kind == ConversationKind::Group && lobby.muted_until == 0 && !lobby.joined
    })
    .await;
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spaces_and_unknown_rooms_make_no_chats() {
    let mut fixture = signed_in(false);
    let space = "!space:example.org";
    let create = json!({ "type": "m.space", "room_version": "11" });
    fixture
        .server
        .set(space, ALICE, "m.room.create", "", create);
    let join = json!({ "membership": "join" });
    fixture.server.set(space, ME, "m.room.member", ME, join);
    let gone = "!gone:example.org";
    let leave = json!({ "membership": "leave" });
    fixture.server.set(gone, ME, "m.room.member", ME, leave);
    fixture.start().await;
    assert!(fixture.chat(space).is_none() && fixture.chat(gone).is_none());
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn messages_have_formatting_answers_and_files() {
    let mut fixture = fixture(false).await;
    let first = fixture.say(LOBBY, words("first"));
    fixture.say(
        LOBBY,
        json!({
            "msgtype": "m.text", "format": "org.matrix.custom.html",
            "body": "> <@alice:example.org> first\n\nso **true**",
            "formatted_body": "<mx-reply>first</mx-reply>so <b>true</b>",
            "m.relates_to": { "m.in_reply_to": { "event_id": first.id } },
        }),
    );
    fixture.say(
        LOBBY,
        json!({
            "msgtype": "m.text", "body": "> <@alice:example.org> first\n\nplain",
            "m.relates_to": { "m.in_reply_to": { "event_id": first.id } },
        }),
    );
    fixture.say(LOBBY, json!({ "msgtype": "m.emote", "body": "waves" }));
    fixture.say(
        LOBBY,
        json!({
            "msgtype": "m.image", "body": "look", "filename": "a.png",
            "url": "mxc://example.org/m1", "info": { "mimetype": "image/png", "size": 4, "w": 3 },
        }),
    );
    fixture.say(LOBBY, json!({ "msgtype": "m.location", "body": "here" }));
    fixture
        .shows(
            LOBBY,
            &["first", "so true", "plain", "* Alice waves", "look", "here"],
        )
        .await;
    let messages = fixture.messages(LOBBY);
    assert_eq!(messages[0].sender_name, "Alice");
    assert_eq!(messages[1].reply_to, Some(first.clone()));
    assert_eq!(messages[1].content.entities[0].kind, EntityKind::Bold);
    let media = &messages[4].content.media[0];
    assert_eq!(
        (media.kind, &*media.name, media.width),
        (MediaKind::Photo, "a.png", 3)
    );
    assert_eq!(messages[5].content.unsupported.as_deref(), Some("location"));

    // In a thread, an answer to nothing in particular is to its start, and
    // answering it stays there.
    let threaded = fixture.say(
        LOBBY,
        json!({
            "msgtype": "m.text", "body": "in a thread",
            "m.relates_to": {
                "rel_type": "m.thread", "event_id": first.id, "is_falling_back": true,
                "m.in_reply_to": { "event_id": "$other" },
            },
        }),
    );
    eventually("it is here", || fixture.messages(LOBBY).len() == 7).await;
    assert_eq!(fixture.messages(LOBBY)[6].reply_to, Some(first.clone()));
    fixture.enqueue(Command::Send {
        conversation: LOBBY.into(),
        content: Content::text("me too"),
        reply_to: Some(threaded.clone()),
        thread: None,
    });
    fixture.sent().await;
    let sent = fixture.server.last_event(LOBBY)["content"].clone();
    assert_eq!(sent["m.relates_to"]["event_id"], first.id);
    assert_eq!(
        sent["m.relates_to"]["m.in_reply_to"]["event_id"],
        threaded.id
    );
    assert_eq!(sent["m.mentions"]["user_ids"], json!([ALICE]));
    fixture.stop().await;
}

/// Servers pass on whatever anybody claims to edit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_author_can_edit() {
    let mut fixture = fixture(false).await;
    let target = fixture.say(LOBBY, words("mine"));
    let mallory = "@mallory:example.org";
    let edit = |text: &str| {
        json!({
            "msgtype": "m.text", "body": text, "m.new_content": words(text),
            "m.relates_to": { "rel_type": "m.replace", "event_id": target.id },
        })
    };
    fixture
        .server
        .post(LOBBY, mallory, "m.room.message", edit("forged"));
    fixture.shows(LOBBY, &["mine"]).await;
    // Nor of one in the same room that came before.
    fixture
        .server
        .post(LOBBY, mallory, "m.room.message", edit("forged"));
    fixture.say(LOBBY, words("next"));
    fixture.shows(LOBBY, &["mine", "next"]).await;
    fixture.say(LOBBY, edit("better"));
    fixture.shows(LOBBY, &["better", "next"]).await;
    assert!(fixture.messages(LOBBY)[0].edited);
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reactions_come_and_go() {
    let mut fixture = fixture(true).await;
    let target = fixture.say(ROOM, words("hi"));
    fixture.shows(ROOM, &["hi"]).await;
    let reaction = |key: &str| {
        json!({ "m.relates_to": {
            "rel_type": "m.annotation", "event_id": target.id, "key": key,
        }})
    };
    let hers = fixture
        .server
        .post(ROOM, ALICE, "m.reaction", reaction("👍"));
    let totals = || {
        let row = fixture.messages(ROOM).remove(0);
        let totals = row.reactions.into_iter();
        totals.map(|t| (t.key, t.count, t.mine)).collect::<Vec<_>>()
    };
    eventually("hers is here", || totals() == [("👍".into(), 1, false)]).await;
    let react = |added: bool| Command::React {
        conversation: ROOM.into(),
        target: target.clone(),
        key: "👍".into(),
        added,
    };
    fixture.enqueue(react(true));
    eventually("mine is here", || totals() == [("👍".into(), 2, true)]).await;
    // In the open, even in an encrypted room.
    assert_eq!(fixture.server.last_event(ROOM)["type"], "m.reaction");
    fixture.enqueue(react(false));
    eventually("mine is gone", || totals() == [("👍".into(), 1, false)]).await;
    assert!(fixture.store.private_all(OURS).unwrap().is_empty());
    fixture.server.redact(ROOM, ALICE, &hers);
    eventually("hers is gone", || totals().is_empty()).await;
    assert!(fixture.store.private_all(REACTION).unwrap().is_empty());
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn own_messages_are_encrypted_edited_and_deleted() {
    let mut fixture = fixture(true).await;
    fixture.say(ROOM, words("hi"));
    fixture.shows(ROOM, &["hi"]).await;
    send(&fixture.store, ROOM, "secret");
    fixture.shows(ROOM, &["hi", "secret"]).await;
    fixture.sent().await;
    let sent = fixture.server.last_event(ROOM);
    assert_eq!(sent["type"], "m.room.encrypted");
    assert!(!sent.to_string().contains("secret"));
    let read = fixture.server.alice_reads(ROOM, &sent).unwrap();
    assert_eq!(read["content"]["body"], "secret");
    let target = RemoteRef::new(ROOM, sent["event_id"].as_str().unwrap());

    fixture.enqueue(Command::Edit {
        conversation: ROOM.into(),
        target: target.clone(),
        content: Content::text("secret!"),
    });
    fixture.shows(ROOM, &["hi", "secret!"]).await;
    let sent = fixture.server.last_event(ROOM);
    let read = fixture.server.alice_reads(ROOM, &sent).unwrap();
    assert_eq!(read["content"]["m.new_content"]["body"], "secret!");
    assert_eq!(sent["content"]["m.relates_to"]["rel_type"], "m.replace");

    fixture.enqueue(Command::Delete {
        conversation: ROOM.into(),
        targets: vec![target],
        for_everyone: true,
    });
    fixture.shows(ROOM, &["hi"]).await;
    fixture.sent().await;
    assert_eq!(fixture.server.last_event(ROOM)["type"], "m.room.redaction");
    fixture.stop().await;
}

/// The key to a message can come after it, or from the backup.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closed_messages_open_when_their_key_comes() {
    let mut fixture = signed_in(true);
    let backed_up = |fixture: &Fixture| std::mem::take(&mut fixture.server.state().backed_up);
    // Before Meron was a device of the account.
    let devices = fixture.server.state().devices.get(ME).cloned();
    fixture.server.change_devices(ME, None);
    fixture.say(ROOM, words("from before"));
    fixture.server.change_devices(ME, devices);
    let keys = backed_up(&fixture);
    assert_eq!(keys.len(), 1);
    fixture.start().await;
    eventually("it is here, closed", || {
        let messages = fixture.messages(ROOM);
        messages.len() == 1 && messages[0].state == MessageState::Undecryptable
    })
    .await;
    assert_eq!(fixture.store.private_all(WAITING).unwrap().len(), 1);
    let id = fixture.messages(ROOM)[0].id;
    eventually("the backup was asked", || {
        fixture.store.next_job(i64::MAX).unwrap().is_none()
    })
    .await;

    // Its next message has the same key, and the backup has it now.
    fixture.server.state().backed_up = keys;
    let edit = json!({
        "msgtype": "m.text", "body": "edited", "m.new_content": words("edited"),
        "m.relates_to": {
            "rel_type": "m.replace",
            "event_id": fixture.messages(ROOM)[0].refs[0].id,
        },
    });
    fixture.say(ROOM, edit);
    fixture.shows(ROOM, &["edited"]).await;
    let message = &fixture.messages(ROOM)[0];
    assert_eq!((message.id, message.state), (id, MessageState::Ok));
    // The new key opens the edit alone; the backup has the one before.
    eventually("nothing waits any longer", || {
        fixture.store.private_all(WAITING).unwrap().is_empty()
    })
    .await;
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn files_go_both_ways() {
    for (room, encrypted) in [(ROOM, true), (LOBBY, false)] {
        let mut fixture = fixture(encrypted).await;
        fixture
            .server
            .state()
            .media
            .insert("m0".into(), b"old".to_vec());
        let picked = fixture.account.dir.join("notes.txt");
        std::fs::write(&picked, b"some notes").unwrap();
        let media = fixture
            .store
            .import_file(&picked, "notes.txt", "text/plain");
        let content = Content {
            media: vec![media.unwrap()],
            ..Content::text("read *this*")
        };
        // Tried twice, uploaded once.
        fixture.server.fail_next_send(SendFault::LostAnswer);
        fixture.enqueue(Command::Send {
            conversation: room.into(),
            content,
            reply_to: None,
            thread: None,
        });
        fixture.shows(room, &["read *this*"]).await;
        fixture.sent().await;
        assert_eq!(fixture.server.state().media.len(), 2);
        let uploaded = fixture.server.state().media["m1"].clone();
        assert_eq!(uploaded == b"some notes", !encrypted);
        let sent = fixture.server.last_event(room);
        let read = fixture.server.alice_reads(room, &sent).unwrap()["content"].clone();
        assert_eq!(
            (&read["msgtype"], &read["filename"]),
            (&json!("m.file"), &json!("notes.txt"))
        );

        let adapter = fixture.server.adapter(&fixture.store);
        eventually("the server's copy is known", || {
            fixture.messages(room)[0].content.media[0]
                .source
                .contains("mxc://")
        })
        .await;
        let media = fixture.messages(room)[0].content.media[0].clone();
        assert_eq!((&*media.name, media.size), ("notes.txt", 10));
        let to = fixture.account.dir.join("back");
        let target = RemoteRef::new(room, "$x");
        adapter.download(room, &target, &media, &to).await.unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"some notes");

        if encrypted {
            // Changed on the way.
            fixture.server.state().media.get_mut("m1").unwrap()[0] ^= 1;
            adapter
                .download(room, &target, &media, &to)
                .await
                .unwrap_err();
        } else {
            let old = Media {
                source: json!({ "url": "mxc://example.org/m0" }).to_string(),
                ..media
            };
            adapter.download(room, &target, &old, &to).await.unwrap();
            assert_eq!(std::fs::read(&to).unwrap(), b"old");
        }
        fixture.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_voice_message_is_sent_as_one() {
    let mut fixture = fixture(false).await;
    let picked = fixture.account.dir.join("note.m4a");
    std::fs::write(&picked, b"hello").unwrap();
    let media = fixture
        .store
        .import_file(&picked, "note.m4a", "audio/mp4")
        .unwrap();
    fixture.enqueue(Command::Send {
        conversation: LOBBY.into(),
        content: Content {
            media: vec![Media {
                kind: MediaKind::Voice,
                duration_ms: 1500,
                ..media
            }],
            ..Content::default()
        },
        reply_to: None,
        thread: None,
    });
    fixture.sent().await;
    let content = fixture.server.last_event(LOBBY)["content"].clone();
    assert_eq!(content["msgtype"], "m.audio");
    assert_eq!(content["info"]["duration"], 1500);
    assert_eq!(content["org.matrix.msc3245.voice"], json!({}));
    assert_eq!(content["org.matrix.msc1767.audio"]["duration"], 1500);
    eventually("the server's copy is one too", || {
        let media = &fixture.messages(LOBBY)[0].content.media[0];
        media.source.contains("mxc://") && media.kind == MediaKind::Voice
    })
    .await;
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_too_large_is_refused() {
    let mut fixture = fixture(false).await;
    let picked = fixture.account.dir.join("big");
    std::fs::write(&picked, b"too large").unwrap();
    let media = fixture.store.import_file(&picked, "big", "text/plain");
    fixture.enqueue(Command::Send {
        conversation: LOBBY.into(),
        content: Content {
            media: vec![media.unwrap()],
            ..Content::default()
        },
        reply_to: None,
        thread: None,
    });
    eventually("it is refused", || {
        let outbox = fixture.store.outbox().unwrap();
        outbox.len() == 1 && outbox[0].state == OutboxState::Failed
    })
    .await;
    assert!(
        fixture.store.outbox().unwrap()[0]
            .error
            .contains("too large")
    );
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reading_is_told_both_ways() {
    let mut fixture = signed_in(false);
    let first = fixture.say(LOBBY, words("one"));
    fixture.server.reads(LOBBY, ME, &first.id);
    fixture.say(LOBBY, words("two"));
    fixture.server.state().unread = 1;
    fixture.start().await;
    let unread = || fixture.chat(LOBBY).unwrap().unread;
    assert_eq!(unread(), 1);
    let last = fixture.say(LOBBY, words("three"));
    eventually("it counts", || unread() == 2).await;

    let position = fixture.messages(LOBBY)[2].position;
    fixture.enqueue(Command::MarkRead {
        conversation: LOBBY.into(),
        position,
    });
    fixture.sent().await;
    assert_eq!(unread(), 0);
    let receipts = fixture.requests("POST rooms");
    assert_eq!(receipts.len(), 1);
    assert!(receipts[0].0.ends_with(&*last.id));

    // Read elsewhere, up to a reaction.
    fixture.say(LOBBY, words("four"));
    eventually("it counts", || unread() == 1).await;
    let content = json!({ "m.relates_to": {
        "rel_type": "m.annotation", "event_id": last.id, "key": "x",
    }});
    let reaction = fixture.server.post(LOBBY, ALICE, "m.reaction", content);
    fixture.server.reads(LOBBY, ME, &reaction);
    eventually("it is read", || unread() == 0).await;

    send(&fixture.store, LOBBY, "seen?");
    fixture.sent().await;
    let mine = fixture.server.last_event(LOBBY);
    fixture
        .server
        .reads(LOBBY, ALICE, mine["event_id"].as_str().unwrap());
    let chat = fixture.chat(LOBBY).unwrap().id;
    eventually("she has read it", || {
        let read = fixture.store.read_marker(chat, ALICE).unwrap();
        read.is_some_and(|read| read >= fixture.messages(LOBBY).last().unwrap().position)
    })
    .await;
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn typing_is_passed_on() {
    let mut fixture = fixture(false).await;
    let mut events = fixture.store.subscribe();
    let users = json!({ "user_ids": [ME, ALICE] });
    fixture
        .server
        .room_data(LOBBY, "ephemeral", "m.typing", users);
    let typing = loop {
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv()).await;
        if let ChatEvent::Ephemeral(event) = event.expect("nobody writes").unwrap() {
            break event;
        }
    };
    let (conversation, actor) = (LOBBY.into(), ALICE.into());
    assert_eq!(
        typing,
        Ephemeral::Typing {
            conversation,
            actor
        }
    );
    fixture.stop().await;
}

/// More was missed than a sync brings, and the server's count covers it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_was_missed_counts_as_unread_and_can_be_fetched() {
    let mut fixture = fixture(false).await;
    let first = fixture.say(LOBBY, words("first"));
    fixture.server.reads(LOBBY, ME, &first.id);
    fixture.shows(LOBBY, &["first"]).await;
    eventually("it is read", || fixture.chat(LOBBY).unwrap().unread == 0).await;
    fixture.stop().await;
    for i in 0..40 {
        fixture.say(LOBBY, words(&format!("missed {i}")));
    }
    fixture.server.state().unread = 40;
    fixture.start().await;
    eventually("they are here", || fixture.messages(LOBBY).len() == 31).await;
    let chat = fixture.chat(LOBBY).unwrap();
    assert_eq!(chat.unread, 40);
    let gaps = fixture.store.gaps(chat.id).unwrap();
    assert_eq!(gaps.len(), 1);
    let runtime = fixture.runtime.as_ref().unwrap();
    runtime
        .load_history(LOBBY, Some(gaps[0].1), 50)
        .await
        .unwrap();
    assert_eq!(stored(&fixture.store), fixture.server.contents());
    assert!(fixture.store.gaps(chat.id).unwrap().is_empty());
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_ended_session_is_noticed_and_sends_wait() {
    let mut fixture = fixture(false).await;
    fixture.server.state().signed_out = true;
    fixture.say(LOBBY, words("wake up"));
    let runtime = fixture.runtime.as_ref().unwrap();
    eventually("it is noticed", || runtime.is_signed_out()).await;
    let adapter = fixture.server.adapter(&fixture.store);
    adapter.sign_out().await.unwrap();

    // Another device now: to the server, what was tried is new.
    let command = Command::MarkRead {
        conversation: LOBBY.into(),
        position: 0,
    };
    let mut prepared = adapter.prepare("t", command).unwrap();
    prepared.identity = b"OLDER".to_vec();
    let outcome = adapter.execute(&prepared).await.unwrap();
    assert!(matches!(outcome, Outcome::Rejected(_)));
    fixture.stop().await;
}

fn step_of(kind: &str) -> AuthStep {
    match kind {
        "username" => AuthStep::Username { browser: false },
        "password" => AuthStep::Password {
            hint: String::new(),
            browser: false,
        },
        "recovery" => AuthStep::Code {
            hint: "recovery".into(),
            resend_after: None,
        },
        _ => AuthStep::Server,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signing_in_with_a_password() {
    let account = Account::new();
    let store = account.open();
    let server = Server::new(false);
    server.state().password_only = true;
    let adapter = server.matrix_adapter(&store);
    let answer = async |input| adapter.authenticate(input).await;
    assert_eq!(answer(AuthInput::Start).await.unwrap(), AuthStep::Server);
    let nowhere = AuthInput::Server("nowhere.example.net".into());
    assert!(answer(nowhere).await.is_err());
    for open in ["http://example.org", "http://10.0.0.1:8008"] {
        let err = answer(AuthInput::Server(open.into())).await.unwrap_err();
        assert!(err.to_string().contains("https"));
    }
    let typed = AuthInput::Server("example.org".into());
    assert_eq!(answer(typed).await.unwrap(), step_of("username"));
    let typed = AuthInput::Server("@me:example.org".into());
    assert_eq!(answer(typed).await.unwrap(), step_of("password"));
    let wrong = AuthInput::Password("guess".into());
    assert_eq!(answer(wrong).await.unwrap(), step_of("password"));
    assert!(!adapter.is_signed_in().unwrap());
    let right = AuthInput::Password("secret".into());
    let done = AuthStep::Done {
        remote_id: ME.into(),
        name: "Me".into(),
    };
    assert_eq!(answer(right).await.unwrap(), done);
    assert_eq!(adapter.identity().unwrap().as_deref(), Some(ME));
    // The page would lead nowhere here.
    assert!(answer(AuthInput::Browser).await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signing_in_on_a_web_page() {
    let account = Account::new();
    let server = Server::new(false);
    let adapter = server.matrix_adapter(&account.open());
    let answer = async |input| adapter.authenticate(input).await.unwrap();
    answer(AuthInput::Start).await;
    let page = answer(AuthInput::Server("example.org".into())).await;
    let AuthStep::Browser { url } = &page else {
        panic!("{page:?}");
    };
    let url = url::Url::parse(url).unwrap();
    assert_eq!(url.path(), "/_matrix/client/v3/login/sso/redirect");
    let back = url.query_pairs().next().unwrap().1.into_owned();
    assert_eq!(answer(AuthInput::Poll).await, page);

    let back = url::Url::parse(&back).unwrap();
    let visit = async |target: String| {
        let address = ("127.0.0.1", back.port().unwrap());
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        let request = format!("GET {target} HTTP/1.1\r\nHost: x\r\n\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        answer
    };
    // Someone else's page can't sign the user in to another account.
    assert!(visit("/?loginToken=evil".into()).await.contains("404"));
    assert_eq!(answer(AuthInput::Poll).await, page);
    let target = format!("{}?loginToken=token", back.path());
    assert!(visit(target).await.contains("200 OK"));
    let mut step = page.clone();
    for _ in 0..100 {
        step = answer(AuthInput::Poll).await;
        if step != page {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(matches!(step, AuthStep::Done { .. }));

    // Pasted, for when Meron runs on another computer.
    answer(AuthInput::Start).await;
    let page = answer(AuthInput::Server("example.org".into())).await;
    let nothing = AuthInput::Callback("http://127.0.0.1:9/".into());
    assert_eq!(answer(nothing).await, page);
    let pasted = AuthInput::Callback(" http://127.0.0.1:9/x?loginToken=token\n".into());
    assert!(matches!(answer(pasted).await, AuthStep::Done { .. }));
}

/// Give the account an identity and a vault, as another app of its would.
async fn with_vault(server: &Arc<Server>, key: &SecretStorageKey) -> String {
    let me = <&ruma::UserId>::try_from(ME).unwrap();
    let phone = OlmMachine::new(me, "PHONE".into()).await;
    let made = phone.bootstrap_cross_signing(false).await.unwrap();
    let signing = made.upload_signing_keys_req;
    let public = [
        ("master_keys", json!(signing.master_key)),
        ("self_signing_keys", json!(signing.self_signing_key)),
        ("user_signing_keys", json!(signing.user_signing_key)),
    ];
    for (kind, public) in public {
        let mut state = server.state();
        let keys = state.signing.entry(kind.into()).or_default();
        keys.insert(ME.into(), public);
    }
    let private = phone.export_cross_signing_keys().await.unwrap().unwrap();
    let backup = server.backup_secret();
    for (name, secret) in [
        (
            SecretName::CrossSigningMasterKey,
            private.master_key.clone().unwrap(),
        ),
        (
            SecretName::CrossSigningSelfSigningKey,
            private.self_signing_key.clone().unwrap(),
        ),
        (
            SecretName::CrossSigningUserSigningKey,
            private.user_signing_key.clone().unwrap(),
        ),
        (SecretName::RecoveryKey, backup),
    ] {
        let locked = key.encrypt(secret.into_bytes(), &name);
        let content = json!({ "encrypted": { key.key_id(): locked } });
        server.account_data(name.as_str(), content);
    }
    server.account_data(
        "m.secret_storage.default_key",
        json!({ "key": key.key_id() }),
    );
    let kind = key.event_type().to_string();
    server.account_data(&kind, serde_json::to_value(key.event_content()).unwrap());
    key.to_base58()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_recovery_key_has_the_device_trusted_and_opens_older_messages() {
    let server = Server::new(true);
    let from_before = "from before";
    server.say(ROOM, from_before);
    let typed = with_vault(&server, &SecretStorageKey::new()).await;
    let account = Account::new();
    let store = account.open();
    let adapter = server.matrix_adapter(&store);
    let answer = async |input| adapter.authenticate(input).await.unwrap();
    answer(AuthInput::Start).await;
    answer(AuthInput::Server("example.org".into())).await;
    let pasted = AuthInput::Callback("http://127.0.0.1:9/?loginToken=token".into());
    assert_eq!(answer(pasted).await, step_of("recovery"));
    let wrong = AuthInput::Code("not it".into());
    assert_eq!(answer(wrong).await, step_of("recovery"));
    // Something else going wrong takes nothing away.
    server.state().profile_is_down = true;
    let again = AuthInput::Code(typed.clone());
    assert!(adapter.authenticate(again).await.is_err());
    let step = answer(AuthInput::Code(typed)).await;
    assert!(matches!(step, AuthStep::Done { .. }));

    // Anyone can tell that the account vouches for it.
    let me = <&ruma::UserId>::try_from(ME).unwrap();
    let other = OlmMachine::new(<&ruma::UserId>::try_from(ALICE).unwrap(), "X".into()).await;
    let (id, query) = other.query_keys_for_users([me]);
    let mut request = ruma::api::client::keys::get_keys::v3::Request::new();
    request.device_keys = query.device_keys;
    let keys = server.client(ALICE).ask(request).await.unwrap();
    other.mark_request_as_sent(&id, &keys).await.unwrap();
    let device = other.get_device(me, DEVICE.into(), None).await.unwrap();
    assert!(device.unwrap().is_cross_signed_by_owner());
    let identity = other.get_identity(me, None).await.unwrap();
    assert!(matches!(identity, Some(UserIdentity::Other(_))));

    let runtime = AccountRuntime::start(store.clone(), Arc::new(adapter));
    let runtime = runtime.await.unwrap();
    same_as_service(&store, &server).await;
    assert_eq!(server.contents()[ROOM][0].1, from_before);
    runtime.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_recovery_key_can_be_left_out() {
    let server = Server::new(true);
    let passphrase = SecretStorageKey::new_from_passphrase("correct horse");
    with_vault(&server, &passphrase).await;
    let account = Account::new();
    let adapter = server.matrix_adapter(&account.open());
    let answer = async |input| adapter.authenticate(input).await.unwrap();
    for (typed, trusted) in [("", false), ("correct horse", true)] {
        answer(AuthInput::Start).await;
        answer(AuthInput::Server("example.org".into())).await;
        let pasted = AuthInput::Callback("http://127.0.0.1:9/?loginToken=token".into());
        assert_eq!(answer(pasted).await, step_of("recovery"));
        let step = answer(AuthInput::Code(typed.into())).await;
        assert!(matches!(step, AuthStep::Done { .. }));
        let state = server.state();
        let signed = state.requests.iter();
        let signed = signed.filter(|(what, _)| what == "POST keys/signatures/upload");
        assert_eq!(signed.count() > 0, trusted);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_picture_is_fetched_when_it_changes() {
    let fixture = signed_in(false);
    let adapter = fixture.server.adapter(&fixture.store);
    assert_eq!(adapter.picture("").await.unwrap(), Picture::Without);
    let url = "mxc://example.org/m5";
    let image = b"png".to_vec();
    fixture.server.state().avatar = Some(url.into());
    fixture
        .server
        .state()
        .media
        .insert("m5".into(), image.clone());
    let id = url.to_string();
    assert_eq!(
        adapter.picture("").await.unwrap(),
        Picture::New { id, image }
    );
    assert_eq!(adapter.picture(url).await.unwrap(), Picture::Same);
}

#[test]
fn muted_rooms_are_those_with_a_rule_of_their_own() {
    let rules = json!({ "global": {
        "override": [
            { "rule_id": ".m.rule.master", "enabled": false, "actions": [], "conditions": [] },
            { "rule_id": "!a:x", "enabled": true, "actions": ["dont_notify"], "conditions": [
                { "kind": "event_match", "key": "room_id", "pattern": "!a:x" }] },
            { "rule_id": "two", "enabled": true, "actions": [], "conditions": [
                { "kind": "event_match", "key": "room_id", "pattern": "!b:x" },
                { "kind": "event_match", "key": "sender", "pattern": "@x:x" }] },
        ],
        "room": [
            { "rule_id": "!c:x", "enabled": true, "actions": [] },
            { "rule_id": "!d:x", "enabled": true, "actions": ["notify"] },
            { "rule_id": "!e:x", "enabled": false, "actions": [] },
        ],
    }});
    let (muted, mentions) = muted_rooms(&rules);
    assert_eq!(muted.into_iter().collect::<Vec<_>>(), ["!a:x"]);
    assert_eq!(mentions.into_iter().collect::<Vec<_>>(), ["!c:x"]);
}

const CLUB: &str = "!club:example.org";

/// A room this account isn't in.
fn club(server: &Server, kind: Value) {
    let mut create = json!({ "room_version": "11" });
    if !kind.is_null() {
        create["type"] = kind;
    }
    server.set(CLUB, ALICE, "m.room.create", "", create);
    let content = json!({ "membership": "join", "displayname": "Alice" });
    server.set(CLUB, ALICE, "m.room.member", ALICE, content);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn invitations_are_answered() {
    let mut fixture = fixture(false).await;
    club(&fixture.server, Value::Null);
    let act = async |fixture: &Fixture, action| fixture.runtime.as_ref().unwrap().act(action).await;
    let conversation = || CLUB.to_string();
    fixture.server.invite(CLUB, true);
    eventually("it is here", || fixture.chat(CLUB).is_some()).await;
    let chat = fixture.chat(CLUB).unwrap();
    assert_eq!(
        (&*chat.title, chat.kind),
        ("Alice", ConversationKind::Direct)
    );
    assert_eq!(chat.invited_by.as_deref(), Some("Alice"));
    assert!(!chat.joined);
    assert_eq!(fixture.store.unread_messages().unwrap(), 1);

    let decline = Action::Decline {
        conversation: conversation(),
        block: false,
    };
    assert_eq!(act(&fixture, decline).await.unwrap(), None);
    assert!(fixture.chat(CLUB).is_none());

    // Invited again, and it goes on to be told apart from groups.
    fixture.server.invite(CLUB, true);
    eventually("it is here", || fixture.chat(CLUB).is_some()).await;
    let id = fixture.chat(CLUB).unwrap().id;
    let accept = Action::Accept {
        conversation: conversation(),
    };
    assert_eq!(
        act(&fixture, accept.clone()).await.unwrap().as_deref(),
        Some(CLUB)
    );
    fixture.server.alice_says(CLUB, words("welcome"));
    fixture.shows(CLUB, &["welcome"]).await;
    let chat = fixture.chat(CLUB).unwrap();
    assert!(chat.joined && chat.invited_by.is_none() && chat.id == id);
    let direct = || fixture.chat(CLUB).unwrap().kind == ConversationKind::Direct;
    eventually("it is direct", direct).await;
    assert_eq!(
        fixture.server.state().account_data["m.direct"].1,
        json!({ ALICE: [CLUB] })
    );
    // There is none any more.
    assert!(act(&fixture, accept).await.is_err());
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn declining_does_not_leave_a_room_joined_elsewhere() {
    let mut fixture = fixture(false).await;
    club(&fixture.server, Value::Null);
    fixture.server.invite(CLUB, false);
    eventually("it is here", || fixture.chat(CLUB).is_some()).await;
    fixture.stop().await;
    fixture.server.state().invites.remove(CLUB);
    let join = json!({ "membership": "join" });
    fixture.server.set(CLUB, ME, "m.room.member", ME, join);
    let sink = Sink {
        store: fixture.store.clone(),
        generation: fixture.store.begin_run().unwrap(),
    };
    let adapter = fixture.server.adapter(&fixture.store);
    let decline = Action::Decline {
        conversation: CLUB.into(),
        block: false,
    };
    assert!(adapter.act(decline, sink).await.is_err());
    assert!(fixture.requests("POST rooms").is_empty());
    fixture.start().await;
    eventually("it is joined", || {
        fixture.chat(CLUB).is_some_and(|chat| chat.joined)
    })
    .await;
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_room_that_was_left_can_be_read() {
    let mut fixture = fixture(false).await;
    fixture.say(LOBBY, words("goodbye"));
    fixture.shows(LOBBY, &["goodbye"]).await;
    eventually("it is unread", || fixture.chat(LOBBY).unwrap().unread == 1).await;
    let leave = json!({ "membership": "leave" });
    fixture.server.set(LOBBY, ALICE, "m.room.member", ME, leave);
    eventually("it is left", || !fixture.chat(LOBBY).unwrap().joined).await;
    fixture.enqueue(Command::MarkRead {
        conversation: LOBBY.into(),
        position: fixture.messages(LOBBY)[0].position,
    });
    fixture.sent().await;
    assert_eq!(fixture.chat(LOBBY).unwrap().unread, 0);
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_invitation_can_be_taken_back() {
    let mut fixture = fixture(false).await;
    club(&fixture.server, Value::Null);
    fixture.server.invite(CLUB, false);
    eventually("it is here", || fixture.chat(CLUB).is_some()).await;
    let gone = json!({ "membership": "leave" });
    fixture.server.set(CLUB, ALICE, "m.room.member", ME, gone);
    eventually("it is gone", || fixture.chat(CLUB).is_none()).await;
    assert!(
        fixture
            .store
            .private_all(super::room::INVITES)
            .unwrap()
            .is_empty()
    );
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rooms_are_joined_by_address() {
    let mut fixture = fixture(false).await;
    club(&fixture.server, Value::Null);
    let name = json!({ "name": "The club" });
    fixture.server.set(CLUB, ALICE, "m.room.name", "", name);
    let join = async |address: &str| {
        let address = address.into();
        let runtime = fixture.runtime.as_ref().unwrap();
        runtime.act(Action::Join { address }).await
    };
    assert!(join("nonsense").await.is_err());
    assert!(join("#nowhere:example.org").await.is_err());
    // One it is in already.
    let lobby = fixture.chat(LOBBY).unwrap();
    assert_eq!(
        join("#lobby:example.org").await.unwrap().as_deref(),
        Some(LOBBY)
    );
    assert_eq!(fixture.chat(LOBBY).unwrap().id, lobby.id);
    let link = "https://matrix.to/#/!club:example.org?via=example.net";
    assert_eq!(join(link).await.unwrap().as_deref(), Some(CLUB));
    // At once, so that it can be shown.
    assert!(fixture.chat(CLUB).is_some());
    eventually("it has its name", || {
        fixture.chat(CLUB).unwrap().title == "The club"
    })
    .await;
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spaces_group_rooms() {
    let mut fixture = signed_in(false);
    let server = fixture.server.clone();
    club(&server, json!("m.space"));
    server.set(CLUB, ALICE, "m.room.name", "", json!({ "name": "Club" }));
    let inner = "!inner:example.org";
    server.set(
        inner,
        ALICE,
        "m.room.create",
        "",
        json!({ "type": "m.space" }),
    );
    server.set(
        inner,
        ME,
        "m.room.member",
        ME,
        json!({ "membership": "join" }),
    );
    let via = json!({ "via": ["example.org"] });
    let first = json!({ "via": ["example.org"], "order": "a" });
    for (space, child, content) in [
        (CLUB, LOBBY, &via),
        (CLUB, inner, &first),
        (CLUB, "!elsewhere:example.org", &via),
        (inner, ROOM, &via),
        (inner, CLUB, &via),
    ] {
        server.set(space, ALICE, "m.space.child", child, content.clone());
    }
    fixture.start().await;
    let grouped = |store: &ChatStore| {
        let rows = store.containers().unwrap().into_iter();
        let rows = rows.map(|row| (row.title, row.conversations));
        rows.collect::<std::collections::BTreeMap<_, _>>()
    };
    let (room, lobby) = (
        fixture.chat(ROOM).unwrap().id,
        fixture.chat(LOBBY).unwrap().id,
    );
    assert_eq!(grouped(&fixture.store)[inner], [room]);
    assert!(!grouped(&fixture.store).contains_key("Club"));

    // Invited to a space, which looks like any other until it is joined.
    server.invite(CLUB, false);
    eventually("it is here", || fixture.chat(CLUB).is_some()).await;
    let conversation = CLUB.into();
    let accept = fixture
        .runtime
        .as_ref()
        .unwrap()
        .act(Action::Accept { conversation });
    assert_eq!(accept.await.unwrap(), None);
    eventually("it is a space", || {
        grouped(&fixture.store).get("Club") == Some(&vec![room, lobby])
            && fixture.chat(CLUB).is_none()
    })
    .await;

    server.set(CLUB, ALICE, "m.space.child", LOBBY, json!({}));
    eventually("it is out", || grouped(&fixture.store)["Club"] == [room]).await;
    server.set(
        ROOM,
        ALICE,
        "m.room.member",
        ME,
        json!({ "membership": "leave" }),
    );
    eventually("nothing is in it", || {
        grouped(&fixture.store)["Club"].is_empty()
    })
    .await;
    server.set(
        CLUB,
        ALICE,
        "m.room.member",
        ME,
        json!({ "membership": "leave" }),
    );
    eventually("it is gone", || {
        !grouped(&fixture.store).contains_key("Club")
    })
    .await;
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_mentions_count_where_that_is_set() {
    let mut fixture = signed_in(false);
    let rule = json!({ "rule_id": LOBBY, "actions": [], "enabled": true });
    let first = fixture.say(LOBBY, words("first"));
    fixture.server.reads(LOBBY, ME, &first.id);
    fixture
        .server
        .account_data("m.push_rules", json!({ "global": { "room": [rule] } }));
    fixture.start().await;
    let chat = || fixture.chat(LOBBY).unwrap();
    assert!(chat().mentions_only && chat().muted_until == 0);
    let news = |at: usize| {
        fixture
            .store
            .is_news(fixture.messages(LOBBY)[at].id)
            .unwrap()
    };

    let saying = |text: &str, mentions: Value| {
        let mut content = words(text);
        content["m.mentions"] = mentions;
        content
    };
    fixture.say(LOBBY, saying("to all", json!({})));
    fixture.say(LOBBY, saying("to you", json!({ "user_ids": [ME] })));
    let everyone = saying("everyone", json!({ "room": true }));
    fixture.say(LOBBY, everyone.clone());
    fixture.say(LOBBY, words("@me:example.org: from an older app"));
    eventually("they are here", || chat().unread == 4).await;
    // Alice may not address everyone.
    assert_eq!(chat().unread_mentions, 2);
    assert_eq!([1, 2, 3, 4].map(news), [false, true, false, true]);
    assert_eq!(fixture.store.unread_messages().unwrap(), 2);

    let powers = json!({ "users": { ALICE: 50 } });
    fixture
        .server
        .set(LOBBY, ALICE, "m.room.power_levels", "", powers);
    fixture.say(LOBBY, everyone);
    eventually("now she may", || chat().unread_mentions == 3).await;
    fixture.enqueue(Command::MarkRead {
        conversation: LOBBY.into(),
        position: fixture.messages(LOBBY)[4].position,
    });
    eventually("they are read", || chat().unread_mentions == 1).await;

    fixture
        .server
        .account_data("m.push_rules", json!({ "global": {} }));
    eventually("all count again", || !chat().mentions_only).await;
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn threads_are_shown_whole() {
    let mut fixture = signed_in(false);
    let root = fixture.say(LOBBY, words("root"));
    let answer = |text: &str| {
        let mut content = words(text);
        content["m.relates_to"] = json!({ "rel_type": "m.thread", "event_id": root.id });
        content
    };
    fixture.say(LOBBY, answer("one"));
    for i in 0..40 {
        fixture.say(LOBBY, words(&format!("other {i}")));
    }
    let gone = "@gone:example.org";
    let left = json!({ "membership": "leave", "displayname": "Gone" });
    fixture.server.set(LOBBY, gone, "m.room.member", gone, left);
    fixture
        .server
        .post(LOBBY, gone, "m.room.message", answer("two"));
    fixture.start().await;
    let chat = fixture.chat(LOBBY).unwrap();
    assert!(chat.capabilities.start_threads);
    let page = |thread: &str| {
        crate::chat::view::page(
            &fixture.store,
            "a",
            chat.id,
            thread,
            "",
            100,
            now_ms(),
            Offers {
                blocks: true,
                ..Offers::default()
            },
            false,
        )
        .unwrap()
    };
    let texts = || -> Vec<String> {
        let messages = page(&root.id).messages.into_iter().rev();
        messages
            .map(|message| message.runs[0].text.clone())
            .collect()
    };
    assert_eq!(texts(), ["two"]);
    let gaps = fixture.store.gaps(chat.id).unwrap();
    let runtime = fixture.runtime.as_ref().unwrap();
    for _ in 0..2 {
        runtime.load_thread(LOBBY, &root.id).await.unwrap();
        assert_eq!(texts(), ["root", "one", "two"]);
    }
    // The rest is still known to be missing, and comes in its place.
    assert_eq!(fixture.store.gaps(chat.id).unwrap(), gaps);
    assert_eq!(fixture.chat(LOBBY).unwrap().unread, chat.unread);
    // Asked for from the middle, right before one of the thread.
    let one = fixture.messages(LOBBY)[1].position;
    assert!(one < gaps[0].1);
    runtime.load_history(LOBBY, Some(one), 50).await.unwrap();
    assert!(fixture.store.gaps(chat.id).unwrap().is_empty());
    assert_eq!(stored(&fixture.store), fixture.server.contents());
    let all = page("").messages;
    let first = all.last().unwrap();
    assert_eq!(
        (&first.thread, first.in_thread, first.replies),
        (&root.id, false, 2)
    );
    assert!(all[0].in_thread && all[0].thread == root.id);

    fixture.enqueue(Command::Send {
        conversation: LOBBY.into(),
        content: Content::text("three"),
        reply_to: None,
        thread: Some(root.id.clone()),
    });
    assert_eq!(texts(), ["root", "one", "two", "three"]);
    fixture.sent().await;
    let sent = fixture.server.last_event(LOBBY)["content"]["m.relates_to"].clone();
    assert_eq!(
        (&sent["rel_type"], &sent["event_id"]),
        (&json!("m.thread"), &json!(root.id))
    );
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_room_has_no_say_over_another() {
    let mut fixture = fixture(false).await;
    let hers = fixture.say(ROOM, words("stays"));
    let heart = json!({ "m.relates_to": {
        "rel_type": "m.annotation", "event_id": hers.id, "key": "+",
    }});
    let reaction = fixture.server.post(ROOM, ALICE, "m.reaction", heart);
    let hearts = || {
        let messages = fixture.messages(ROOM);
        messages
            .first()
            .map_or(0, |message| message.reactions.len())
    };
    eventually("it is here", || hearts() == 1).await;
    let nay = json!({ "m.relates_to": {
        "rel_type": "m.annotation", "event_id": hers.id, "key": "-",
    }});
    fixture.server.post(LOBBY, ALICE, "m.reaction", nay);
    for target in [&hers.id, &reaction] {
        let content = json!({ "redacts": target });
        fixture
            .server
            .post(LOBBY, ALICE, "m.room.redaction", content);
    }
    let mut edit = words("changed");
    edit["m.new_content"] = words("changed");
    edit["m.relates_to"] = json!({ "rel_type": "m.replace", "event_id": hers.id });
    fixture.server.post(LOBBY, ALICE, "m.room.message", edit);
    fixture.say(LOBBY, words("done"));
    fixture.shows(LOBBY, &["done"]).await;
    assert_eq!(fixture.texts(ROOM), ["stays"]);
    assert_eq!(hearts(), 1);
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deleted_edit_is_undone() {
    for encrypted in [false, true] {
        let mut fixture = fixture(encrypted).await;
        let target = fixture.say(ROOM, words("original"));
        let mut edits = Vec::new();
        for text in ["first", "second"] {
            let mut edit = words(&format!("* {text}"));
            edit["m.new_content"] = words(text);
            edit["m.relates_to"] = json!({ "rel_type": "m.replace", "event_id": target.id });
            edits.push(fixture.say(ROOM, edit));
            fixture.shows(ROOM, &[text]).await;
        }
        fixture.server.redact(ROOM, ALICE, &edits[1].id);
        fixture.shows(ROOM, &["first"]).await;
        fixture.server.redact(ROOM, ALICE, &edits[0].id);
        fixture.shows(ROOM, &["original"]).await;
        fixture.stop().await;
    }
}

/// What was known of it is from before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_room_joined_again_waits_for_what_it_is_like_now() {
    let mut fixture = fixture(false).await;
    fixture.say(LOBBY, words("hello"));
    fixture.shows(LOBBY, &["hello"]).await;
    let leave = json!({ "membership": "leave" });
    fixture.server.set(LOBBY, ME, "m.room.member", ME, leave);
    eventually("it is left", || !fixture.chat(LOBBY).unwrap().joined).await;
    assert_eq!(
        fixture.chat(LOBBY).unwrap().capabilities,
        Capabilities::default()
    );
    let adapter = fixture.server.adapter(&fixture.store);
    let command = Command::Send {
        conversation: LOBBY.into(),
        content: Content::text("secret"),
        reply_to: None,
        thread: None,
    };
    let prepared = adapter.prepare("t", command.clone()).unwrap();
    let outcome = adapter.execute(&prepared).await.unwrap();
    assert!(matches!(outcome, Outcome::Rejected(_)));
    fixture.stop().await;
    let how = json!({ "algorithm": "m.megolm.v1.aes-sha2" });
    fixture
        .server
        .set(LOBBY, ALICE, "m.room.encryption", "", how);

    // Without syncing, nothing is known of it yet.
    let generation = fixture.store.begin_run().unwrap();
    let sink = Sink {
        store: fixture.store.clone(),
        generation,
    };
    let address = LOBBY.into();
    let joined = adapter.act(Action::Join { address }, sink).await.unwrap();
    assert_eq!(joined.as_deref(), Some(LOBBY));
    let chat = fixture.chat(LOBBY).unwrap();
    assert!(chat.joined && !chat.capabilities.send);
    let outcome = adapter.execute(&prepared).await.unwrap();
    assert!(matches!(outcome, Outcome::RetryAfter(_)));
    fixture.start().await;
    eventually("it can be written in", || {
        fixture.chat(LOBBY).unwrap().capabilities.send
    })
    .await;
    fixture.enqueue(command);
    fixture.sent().await;
    assert_eq!(fixture.server.last_event(LOBBY)["type"], "m.room.encrypted");
    fixture.stop().await;
}

/// Nor does it say that what is here was read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_closed_edit_is_no_message() {
    let store = Account::new();
    let store = store.open();
    let mut converter = super::convert::Converter::new(&store, ME, now_ms()).unwrap();
    let event = |relation: Value| {
        json!({
            "event_id": "$e", "sender": ALICE, "type": "m.room.encrypted",
            "content": { "m.relates_to": relation },
        })
    };
    let edit = event(json!({ "rel_type": "m.replace", "event_id": "$m" }));
    assert!(!converter.closed(ROOM, &edit, 1, "key").unwrap());
    assert!(
        converter
            .closed(ROOM, &event(Value::Null), 1, "key")
            .unwrap()
    );
}

/// Servers' clocks differ, and the order is this account's server's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_thread_is_whole_whatever_its_clocks_say() {
    let mut fixture = signed_in(false);
    let root = fixture.say(LOBBY, words("root"));
    for text in ["one", "two"] {
        let mut answer = words(text);
        answer["m.relates_to"] = json!({ "rel_type": "m.thread", "event_id": root.id });
        fixture.say(LOBBY, answer);
    }
    for i in 0..40 {
        fixture.say(LOBBY, words(&format!("other {i}")));
    }
    {
        let mut state = fixture.server.state();
        let events = state.rooms.get_mut(LOBBY).unwrap();
        let newest = events.last().unwrap().event["origin_server_ts"].clone();
        for event in events.iter_mut() {
            let body = event.event["content"]["body"].as_str().unwrap_or_default();
            let body = body.to_string();
            if ["root", "one", "two"].contains(&&*body) {
                event.event["origin_server_ts"] = newest.clone();
            }
            if body == "one" {
                event.event["origin_server_ts"] = json!(newest.as_i64().unwrap() + 60_000);
            }
        }
    }
    fixture.start().await;
    let chat = fixture.chat(LOBBY).unwrap().id;
    let runtime = fixture.runtime.as_ref().unwrap();
    runtime.load_thread(LOBBY, &root.id).await.unwrap();
    let rows = fixture.store.timeline_of(chat, &root.id, None, 9).unwrap();
    let texts: Vec<_> = rows.iter().rev().map(|row| &*row.content.text).collect();
    assert_eq!(texts, ["root", "one", "two"]);
    fixture.stop().await;
}

/// The server gives a message with its last edit, which may be all there is of
/// that so far.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_that_came_with_its_message_is_undone_too() {
    let mut fixture = signed_in(false);
    let target = fixture.say(LOBBY, words("original"));
    fixture.start().await;
    fixture.shows(LOBBY, &["original"]).await;
    fixture.stop().await;
    let original = fixture.server.last_event(LOBBY);
    let mut edit = words("* changed");
    edit["m.new_content"] = words("changed");
    edit["m.relates_to"] = json!({ "rel_type": "m.replace", "event_id": target.id });
    let mut bundled = original.clone();
    let edit = json!({
        "event_id": "$edit", "sender": ALICE, "type": "m.room.message", "content": edit,
        "origin_server_ts": now_ms(),
    });
    bundled["unsigned"]["m.relations"]["m.replace"] = edit;
    let other = Account::new();
    let store = other.open();
    let mut converter = super::convert::Converter::new(&store, ME, now_ms()).unwrap();
    converter.event(LOBBY, &bundled, 1, false).unwrap();
    let redaction = json!({
        "event_id": "$gone", "sender": ALICE, "type": "m.room.redaction",
        "content": { "redacts": "$edit" }, "origin_server_ts": now_ms(),
    });
    converter.event(LOBBY, &redaction, 2, false).unwrap();
    assert_eq!(converter.batch.jobs.len(), 1);
}

/// Going back in a room tells what people were called then.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn older_names_do_not_replace_newer_ones() {
    let mut fixture = signed_in(false);
    for i in 0..40 {
        fixture.say(LOBBY, words(&format!("{i}")));
    }
    fixture.start().await;
    let chat = fixture.chat(LOBBY).unwrap().id;
    let name = json!({ "membership": "join", "displayname": "Alicia" });
    fixture
        .server
        .set(ROOM, ALICE, "m.room.member", ALICE, name);
    let known = || fixture.store.actor_name(ALICE).unwrap();
    eventually("she has a new name", || {
        known().as_deref() == Some("Alicia")
    })
    .await;
    let gaps = fixture.store.gaps(chat).unwrap();
    let runtime = fixture.runtime.as_ref().unwrap();
    runtime
        .load_history(LOBBY, Some(gaps[0].1), 50)
        .await
        .unwrap();
    assert!(fixture.store.gaps(chat).unwrap().is_empty());
    assert_eq!(known().as_deref(), Some("Alicia"));
    fixture.stop().await;
}

/// What waited to be sent goes by what the room is like now.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sending_waits_until_the_rooms_are_up_to_date() {
    let mut fixture = fixture(false).await;
    fixture.stop().await;
    let how = json!({ "algorithm": "m.megolm.v1.aes-sha2" });
    fixture
        .server
        .set(LOBBY, ALICE, "m.room.encryption", "", how);
    fixture.enqueue(Command::Send {
        conversation: LOBBY.into(),
        content: Content::text("secret"),
        reply_to: None,
        thread: None,
    });
    let adapter = fixture.server.adapter(&fixture.store);
    let entry = fixture.store.outbox().unwrap().remove(0);
    let prepared = adapter.prepare(&entry.txn, entry.command).unwrap();
    let outcome = adapter.execute(&prepared).await.unwrap();
    assert!(matches!(outcome, Outcome::RetryAfter(_)));
    fixture.start().await;
    fixture.sent().await;
    assert_eq!(fixture.server.last_event(LOBBY)["type"], "m.room.encrypted");
    fixture.stop().await;
}

/// The server didn't see it, and so didn't check who may do that.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deletion_that_is_encrypted_is_none() {
    let mut fixture = fixture(true).await;
    let target = fixture.say(ROOM, words("stays"));
    fixture.shows(ROOM, &["stays"]).await;
    let content = json!({ "redacts": target.id });
    fixture
        .server
        .alice_sends(ROOM, "m.room.redaction", content);
    fixture.say(ROOM, words("after"));
    fixture.shows(ROOM, &["stays", "after"]).await;
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_turns_out_to_be_no_message_goes_away() {
    let mut fixture = signed_in(true);
    let devices = fixture.server.state().devices.get(ME).cloned();
    fixture.server.change_devices(ME, None);
    let content = json!({ "anything": 1 });
    fixture
        .server
        .alice_sends(ROOM, "org.example.other", content);
    fixture.server.change_devices(ME, devices);
    let keys = std::mem::take(&mut fixture.server.state().backed_up);
    fixture.start().await;
    eventually("it is here, closed", || fixture.messages(ROOM).len() == 1).await;
    eventually("the backup was asked", || {
        fixture.store.next_job(i64::MAX).unwrap().is_none()
    })
    .await;
    fixture.server.state().backed_up = keys;
    fixture.say(ROOM, words("hello"));
    fixture.shows(ROOM, &["hello"]).await;
    fixture.stop().await;
}

/// The server's count leaves out what it doesn't announce.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_some_keeps_what_was_unread() {
    let mut fixture = fixture(false).await;
    let first = fixture.say(LOBBY, words("first"));
    fixture.server.reads(LOBBY, ME, &first.id);
    fixture.shows(LOBBY, &["first"]).await;
    eventually("it is read", || fixture.chat(LOBBY).unwrap().unread == 0).await;
    for i in 0..5 {
        fixture.say(LOBBY, words(&format!("unread {i}")));
    }
    eventually("they count", || fixture.chat(LOBBY).unwrap().unread == 5).await;
    fixture.stop().await;
    for i in 0..40 {
        fixture.say(LOBBY, words(&format!("missed {i}")));
    }
    fixture.start().await;
    eventually("more are here", || fixture.messages(LOBBY).len() == 36).await;
    assert_eq!(fixture.chat(LOBBY).unwrap().unread, 35);
    fixture.stop().await;
}

/// Another device read some of what came before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reading_elsewhere_leaves_what_is_missing_unread() {
    let mut fixture = fixture(false).await;
    let first = fixture.say(LOBBY, words("first"));
    fixture.shows(LOBBY, &["first"]).await;
    fixture.stop().await;
    fixture.server.reads(LOBBY, ME, &first.id);
    for i in 0..100 {
        fixture.say(LOBBY, words(&format!("missed {i}")));
    }
    fixture.server.state().unread = 100;
    fixture.start().await;
    eventually("they are here", || fixture.messages(LOBBY).len() == 31).await;
    assert_eq!(fixture.chat(LOBBY).unwrap().unread, 100);
    fixture.stop().await;
}

/// The account's keys may have been replaced by somebody else.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn keys_nobody_verified_verify_nothing() {
    let server = Server::new(true);
    let phone = Phone::new(&server).await;
    let account = Account::new();
    let store = account.open();
    server.sign_in(&store);
    let adapter = Arc::new(server.matrix_adapter(&store));
    let runtime = AccountRuntime::start(store.clone(), adapter.clone());
    let runtime = runtime.await.unwrap();
    eventually("it isn't trusted", || adapter.trust() == Trust::Unverified).await;
    let mut phone = phone;
    phone.sync().await;
    let me = <&ruma::UserId>::try_from(ME).unwrap();
    let device = phone.crypto.machine.get_device(me, DEVICE.into(), None);
    let signed = device.await.unwrap().unwrap().verify().await.unwrap();
    server.client(ME).ask(signed).await.unwrap();
    server.say(LOBBY, "a sync");
    let turn = async || adapter.shared.turn(&server.session()).await.unwrap();
    let mut is_signed = false;
    for _ in 0..200 {
        let turn = turn().await;
        let device = turn.machine.get_device(me, DEVICE.into(), None).await;
        is_signed = device.unwrap().unwrap().is_cross_signed_by_owner();
        turn.done();
        if is_signed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(is_signed);
    server.say(LOBBY, "one more sync");
    same_as_service(&store, &server).await;
    assert_eq!(adapter.trust(), Trust::Unverified);
    runtime.stop().await.unwrap();
}

/// Neither can it say something in advance.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_room_has_no_say_over_what_comes_later_in_another() {
    let mut fixture = signed_in(false);
    let hers = fixture.say(ROOM, words("stays"));
    for i in 0..35 {
        fixture.say(ROOM, words(&format!("later {i}")));
    }
    fixture.server.post(
        LOBBY,
        ALICE,
        "m.room.redaction",
        json!({ "redacts": hers.id }),
    );
    let nay = json!({ "m.relates_to": {
        "rel_type": "m.annotation", "event_id": hers.id, "key": "-",
    }});
    fixture.server.post(LOBBY, ALICE, "m.reaction", nay);
    let mut edit = words("changed");
    edit["m.new_content"] = words("changed");
    edit["m.relates_to"] = json!({ "rel_type": "m.replace", "event_id": hers.id });
    fixture.server.post(LOBBY, ALICE, "m.room.message", edit);
    fixture.start().await;
    let gaps = fixture.store.gaps(fixture.chat(ROOM).unwrap().id).unwrap();
    let runtime = fixture.runtime.as_ref().unwrap();
    runtime
        .load_history(ROOM, Some(gaps[0].1), 50)
        .await
        .unwrap();
    let first = fixture.messages(ROOM).remove(0);
    assert_eq!(first.content.text, "stays");
    assert!(first.reactions.is_empty());
    fixture.stop().await;
}

/// The server can't show it with the message, and it comes first when going
/// back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_encrypted_edit_is_kept_for_its_message() {
    let mut fixture = fixture(true).await;
    fixture.say(ROOM, words("begin"));
    fixture.shows(ROOM, &["begin"]).await;
    fixture.stop().await;
    let target = fixture.say(ROOM, words("old"));
    for i in 0..10 {
        fixture.say(ROOM, words(&format!("between {i}")));
    }
    for text in ["newer", "newest"] {
        let mut edit = words(&format!("* {text}"));
        edit["m.new_content"] = words(text);
        edit["m.relates_to"] = json!({ "rel_type": "m.replace", "event_id": target.id });
        fixture.say(ROOM, edit);
    }
    for i in 0..29 {
        fixture.say(ROOM, words(&format!("after {i}")));
    }
    fixture.start().await;
    let chat = fixture.chat(ROOM).unwrap().id;
    eventually("it caught up", || {
        !fixture.store.gaps(chat).unwrap().is_empty()
    })
    .await;
    // One edit is in this page, and its message in a later one.
    while let Some((_, before)) = fixture.store.gaps(chat).unwrap().pop() {
        let runtime = fixture.runtime.as_ref().unwrap();
        runtime.load_history(ROOM, Some(before), 5).await.unwrap();
    }
    let message = &fixture.messages(ROOM)[1];
    assert_eq!((&*message.content.text, message.edited), ("newest", true));
    assert!(
        fixture
            .store
            .private_all(super::room::EDITS)
            .unwrap()
            .is_empty()
    );
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn those_invited_get_no_keys_once_the_room_says_so() {
    let mut fixture = fixture(true).await;
    let guest = "@guest:example.org";
    let invite = json!({ "membership": "invite" });
    fixture
        .server
        .set(ROOM, ALICE, "m.room.member", guest, invite);
    let members = || -> BTreeSet<String> {
        let members = super::room::load(&fixture.store, super::room::MEMBERS, ROOM);
        members.unwrap().unwrap_or_default()
    };
    let send = |text: &str| {
        fixture.enqueue(Command::Send {
            conversation: ROOM.into(),
            content: Content::text(text),
            reply_to: None,
            thread: None,
        });
    };
    fixture.say(LOBBY, words("synced"));
    fixture.shows(LOBBY, &["synced"]).await;
    send("one");
    fixture.sent().await;
    assert!(members().contains(guest));
    let only_joined = json!({ "history_visibility": "joined" });
    fixture
        .server
        .set(ROOM, ALICE, "m.room.history_visibility", "", only_joined);
    eventually("the list is out of date", || members().is_empty()).await;
    send("two");
    fixture.sent().await;
    assert!(members().contains(ALICE) && !members().contains(guest));
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_is_closed_if_its_room_became_encrypted_meanwhile() {
    let mut fixture = fixture(false).await;
    fixture.server.state().encrypts_meanwhile = true;
    let picked = fixture.account.dir.join("plan");
    std::fs::write(&picked, b"the plan").unwrap();
    let media = fixture.store.import_file(&picked, "plan", "text/plain");
    fixture.enqueue(Command::Send {
        conversation: LOBBY.into(),
        content: Content {
            media: vec![media.unwrap()],
            ..Content::default()
        },
        reply_to: None,
        thread: None,
    });
    fixture.sent().await;
    let event = fixture.server.last_event(LOBBY);
    assert_eq!(event["type"], "m.room.encrypted");
    let uploads: Vec<_> = fixture.server.state().media.values().cloned().collect();
    assert_eq!(uploads.len(), 2);
    assert_ne!(uploads[1], b"the plan");
    // As others get it.
    eventually("it came back", || {
        let source = &fixture.messages(LOBBY)[0].content.media[0].source;
        let source = serde_json::from_str::<super::convert::Source>(source);
        source.is_ok_and(|source| source.file.is_some())
    })
    .await;
    fixture.stop().await;
}

/// It was left out at first, and given when signing in again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signing_in_again_with_the_key_opens_what_waits() {
    let server = Server::new(true);
    server.say(ROOM, "from before");
    let typed = with_vault(&server, &SecretStorageKey::new()).await;
    let account = Account::new();
    let store = account.open();
    let adapter = Arc::new(server.matrix_adapter(&store));
    let answer = async |input| adapter.authenticate(input).await.unwrap();
    for key in ["", &typed] {
        answer(AuthInput::Start).await;
        answer(AuthInput::Server("example.org".into())).await;
        let pasted = AuthInput::Callback("http://127.0.0.1:9/?loginToken=token".into());
        answer(pasted).await;
        answer(AuthInput::Code(key.into())).await;
        let runtime = AccountRuntime::start(store.clone(), adapter.clone());
        let runtime = runtime.await.unwrap();
        let waiting = if key.is_empty() { 1 } else { 0 };
        eventually("they are as they should be", || {
            let chats = store.conversations(false).unwrap();
            let Some(room) = chats.iter().find(|chat| chat.remote_id == ROOM) else {
                return false;
            };
            let here = store.timeline(room.id, None, 9).unwrap().len();
            here == 1 && store.private_all(WAITING).unwrap().len() == waiting
        })
        .await;
        runtime.stop().await.unwrap();
    }
    same_as_service(&store, &server).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_to_messages_alone_verifies_nothing() {
    let server = Server::new(true);
    let typed = with_vault(&server, &SecretStorageKey::new()).await;
    for name in ["master", "self_signing", "user_signing"] {
        let name = format!("m.cross_signing.{name}");
        server.state().account_data.remove(&name);
    }
    let mut fixture = signed_in_to(server);
    fixture.start().await;
    let runtime = fixture.runtime.as_ref().unwrap();
    let step = runtime.verify(VerifyInput::Key(typed)).await.unwrap();
    assert_eq!(step, VerifyStep::OnlyUnlocked);
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_late_no_leaves_nothing() {
    let mut fixture = fixture(false).await;
    let conversation = LOBBY.to_string();
    let runtime = fixture.runtime.as_ref().unwrap();
    let decline = runtime.act(Action::Decline {
        conversation,
        block: false,
    });
    assert!(decline.await.is_err());
    assert!(
        fixture
            .requests("POST rooms")
            .iter()
            .all(|(what, _)| !what.ends_with("leave"))
    );
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn writing_in_a_thread_leaves_the_rest_unread() {
    let mut fixture = fixture(false).await;
    let root = fixture.say(LOBBY, words("root"));
    fixture.say(LOBBY, words("other"));
    eventually("they are here", || fixture.chat(LOBBY).unwrap().unread == 2).await;
    let send = |text: &str, thread: Option<String>| {
        fixture.enqueue(Command::Send {
            conversation: LOBBY.into(),
            content: Content::text(text),
            reply_to: None,
            thread,
        });
    };
    send("in there", Some(root.id.clone()));
    fixture.sent().await;
    fixture.enqueue(Command::React {
        conversation: LOBBY.into(),
        target: root.clone(),
        key: "+".into(),
        added: true,
    });
    fixture.sent().await;
    fixture.say(LOBBY, words("later"));
    eventually("it is here", || fixture.messages(LOBBY).len() == 4).await;
    assert_eq!(fixture.chat(LOBBY).unwrap().unread, 3);
    send("out here", None);
    fixture.sent().await;
    eventually("they are read", || fixture.chat(LOBBY).unwrap().unread == 0).await;
    fixture.stop().await;
}

/// The account's other device, which has all its keys.
struct Phone {
    server: Arc<Server>,
    crypto: Crypto,
    seen: u64,
    _account: Account,
}

impl Phone {
    async fn new(server: &Arc<Server>) -> Self {
        let account = Account::new();
        let keys = Arc::new(Keys::new(account.open()));
        let me = <&ruma::UserId>::try_from(ME).unwrap();
        let builder = matrix_sdk_crypto::OlmMachineBuilder::new(me, "PHONE".into());
        let machine = builder
            .with_crypto_store(keys.clone())
            .build()
            .await
            .unwrap();
        let crypto = Crypto { keys, machine };
        let client = server.client(ME);
        crypto.settle(&client).await.unwrap();
        let made = crypto.machine.bootstrap_cross_signing(false).await.unwrap();
        let signing = made.upload_signing_keys_req;
        let public = [
            ("master_keys", json!(signing.master_key)),
            ("self_signing_keys", json!(signing.self_signing_key)),
            ("user_signing_keys", json!(signing.user_signing_key)),
        ];
        for (kind, public) in public {
            let mut state = server.state();
            let keys = state.signing.entry(kind.into()).or_default();
            keys.insert(ME.into(), public);
        }
        client.ask(made.upload_signatures_req).await.unwrap();
        let key = BackupDecryptionKey::from_base64(&server.backup_secret()).unwrap();
        let backup = crypto.machine.backup_machine();
        let version = Some("1".to_string());
        backup
            .save_decryption_key(Some(key), version)
            .await
            .unwrap();
        let mut phone = Self {
            server: server.clone(),
            crypto,
            seen: 0,
            _account: account,
        };
        phone.sync().await;
        phone
    }

    async fn sync(&mut self) {
        let (seq, events) = self.server.for_device(&format!("{ME}/PHONE"), self.seen);
        self.seen = seq;
        let answer = json!({
            "next_batch": "x",
            "to_device": { "events": events },
            "device_lists": { "changed": [ME] },
            "device_one_time_keys_count": { "signed_curve25519": 50 },
            "device_unused_fallback_key_types": ["signed_curve25519"],
        });
        self.crypto.receive(&answer).await.unwrap();
        self.crypto.settle(&self.server.client(ME)).await.unwrap();
    }

    async fn send(&self, message: Option<OutgoingVerificationRequest>) {
        if let Some(OutgoingVerificationRequest::ToDevice(request)) = message {
            let client = self.server.client(ME);
            self.crypto.to_device(&client, &request).await.unwrap();
        }
    }

    fn request(&self) -> Option<VerificationRequest> {
        let me = <&ruma::UserId>::try_from(ME).unwrap();
        let mut all = self.crypto.machine.get_verification_requests(me);
        all.retain(|request| !request.is_cancelled() && !request.is_done());
        all.pop()
    }

    /// Do what the user of another app would, up to seeing the emoji.
    async fn emoji(&mut self) -> Option<(Sas, Vec<String>)> {
        self.sync().await;
        let request = self.request()?;
        if let VerificationRequestState::Requested { .. } = request.state() {
            self.send(request.accept()).await;
        }
        let VerificationRequestState::Transitioned {
            verification: Verification::SasV1(sas),
            ..
        } = request.state()
        else {
            return None;
        };
        if let SasState::Started { .. } = sas.state() {
            self.send(sas.accept()).await;
        }
        let emoji = sas.emoji()?;
        let emoji = emoji.iter().map(|emoji| emoji.symbol.to_string());
        Some((*sas, emoji.collect()))
    }
}

/// Until both show emoji.
async fn both_compare(
    runtime: &AccountRuntime,
    phone: &mut Phone,
) -> (Sas, Vec<String>, Vec<String>) {
    let mut theirs = None;
    for _ in 0..200 {
        theirs = match theirs {
            None => phone.emoji().await,
            theirs => theirs,
        };
        let step = runtime.verify(VerifyInput::Poll).await.unwrap();
        if let (VerifyStep::Compare(ours), Some((sas, theirs))) = (&step, &theirs) {
            let ours = ours.iter().map(|(symbol, _)| symbol.clone()).collect();
            return (sas.clone(), theirs.clone(), ours);
        }
        assert!(
            matches!(step, VerifyStep::Waiting | VerifyStep::Compare(_)),
            "{step:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("they never got to compare");
}

/// Whoever begins, the device ends up trusted and with the key to the backup.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn comparing_emoji_has_the_device_trusted() {
    for phone_asks in [false, true] {
        let server = Server::new(true);
        server.say(ROOM, "from before");
        let mut phone = Phone::new(&server).await;
        let account = Account::new();
        let store = account.open();
        let adapter = server.matrix_adapter(&store);
        let answer = async |input| adapter.authenticate(input).await.unwrap();
        answer(AuthInput::Start).await;
        answer(AuthInput::Server("example.org".into())).await;
        let pasted = AuthInput::Callback("http://127.0.0.1:9/?loginToken=token".into());
        assert!(matches!(answer(pasted).await, AuthStep::Done { .. }));
        let adapter = Arc::new(adapter);
        let runtime = AccountRuntime::start(store.clone(), adapter.clone());
        let runtime = runtime.await.unwrap();
        eventually("it isn't trusted", || adapter.trust() == Trust::Unverified).await;
        eventually("its messages are closed", || {
            store.private_all(WAITING).unwrap().len() == 1
        })
        .await;
        assert_eq!(
            runtime.verify(VerifyInput::Poll).await.unwrap(),
            VerifyStep::Idle
        );

        // It hears of the new device before that says anything.
        phone.sync().await;
        if phone_asks {
            let me = <&ruma::UserId>::try_from(ME).unwrap();
            let identity = phone.crypto.machine.get_identity(me, None).await.unwrap();
            let Some(UserIdentity::Own(identity)) = identity else {
                panic!("no identity");
            };
            let (_, message) = identity.request_verification().await.unwrap();
            phone.send(Some(message)).await;
            eventually("it is asked", || adapter.trust() == Trust::Asked).await;
        } else {
            // One that is given up leaves nothing behind.
            let step = runtime.verify(VerifyInput::Start).await.unwrap();
            assert_eq!(step, VerifyStep::Waiting);
            let step = runtime.verify(VerifyInput::Cancel).await.unwrap();
            assert!(matches!(step, VerifyStep::Cancelled(_)));
        }
        let step = runtime.verify(VerifyInput::Start).await.unwrap();
        assert_eq!(step, VerifyStep::Waiting);
        let (sas, theirs, ours) = both_compare(&runtime, &mut phone).await;
        assert_eq!((theirs, ours.len()), (ours.clone(), 7));
        let step = runtime.verify(VerifyInput::Same).await.unwrap();
        assert_eq!(step, VerifyStep::Confirming);
        assert_ne!(adapter.trust(), Trust::Verified);
        let (messages, signatures) = sas.confirm().await.unwrap();
        for message in messages {
            phone.send(Some(message)).await;
        }
        assert!(signatures.is_none());
        let mut done = false;
        for _ in 0..200 {
            phone.sync().await;
            done |= runtime.verify(VerifyInput::Poll).await.unwrap() == VerifyStep::Done;
            if done && adapter.trust() == Trust::Verified {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(done);
        assert_eq!(adapter.trust(), Trust::Verified);
        // The phone sends the key to the backup when asked for it.
        for _ in 0..200 {
            phone.sync().await;
            if store.private_all(WAITING).unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        same_as_service(&store, &server).await;
        runtime.stop().await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn different_emoji_end_the_comparison() {
    let mut fixture = signed_in(true);
    let mut phone = Phone::new(&fixture.server).await;
    fixture.start().await;
    let runtime = fixture.runtime.as_ref().unwrap();
    runtime.verify(VerifyInput::Start).await.unwrap();
    let (sas, ..) = both_compare(runtime, &mut phone).await;
    let step = runtime.verify(VerifyInput::Different).await.unwrap();
    assert!(matches!(step, VerifyStep::Cancelled(_)));
    phone.sync().await;
    assert!(sas.is_cancelled());
    let step = runtime.verify(VerifyInput::Poll).await.unwrap();
    assert_eq!(step, VerifyStep::Idle);
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_request_to_compare_can_be_turned_down() {
    let fixture = signed_in(true);
    let mut phone = Phone::new(&fixture.server).await;
    let adapter = Arc::new(fixture.server.matrix_adapter(&fixture.store));
    let runtime = AccountRuntime::start(fixture.store.clone(), adapter.clone());
    let runtime = runtime.await.unwrap();
    // Told of the identity first, as it is of the phone.
    eventually("it isn't trusted", || adapter.trust() == Trust::Unverified).await;
    phone.sync().await;
    let me = <&ruma::UserId>::try_from(ME).unwrap();
    let identity = phone.crypto.machine.get_identity(me, None).await.unwrap();
    let Some(UserIdentity::Own(identity)) = identity else {
        panic!("no identity");
    };
    let (request, message) = identity.request_verification().await.unwrap();
    phone.send(Some(message)).await;
    let trust = || adapter.trust();
    eventually("it is asked", || trust() == Trust::Asked).await;
    let step = runtime.verify(VerifyInput::Cancel).await.unwrap();
    assert_eq!(step, VerifyStep::Idle);
    assert_ne!(trust(), Trust::Asked);
    phone.sync().await;
    assert!(request.is_cancelled());
    runtime.stop().await.unwrap();
}

/// It was left out when signing in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_recovery_key_can_be_given_later() {
    let server = Server::new(true);
    server.say(ROOM, "from before");
    let account = Account::new();
    let store = account.open();
    let adapter = Arc::new(server.matrix_adapter(&store));
    let typed = with_vault(&server, &SecretStorageKey::new()).await;
    let answer = async |input| adapter.authenticate(input).await.unwrap();
    answer(AuthInput::Start).await;
    answer(AuthInput::Server("example.org".into())).await;
    let pasted = AuthInput::Callback("http://127.0.0.1:9/?loginToken=token".into());
    answer(pasted).await;
    answer(AuthInput::Code(String::new())).await;
    let runtime = AccountRuntime::start(store.clone(), adapter.clone());
    let runtime = runtime.await.unwrap();
    eventually("it isn't trusted", || adapter.trust() == Trust::Unverified).await;
    eventually("its messages are closed", || {
        store.private_all(WAITING).unwrap().len() == 1
    })
    .await;
    eventually("it says so", || adapter.is_locked()).await;
    let wrong = runtime.verify(VerifyInput::Key("no".into())).await.unwrap();
    assert_eq!(wrong, VerifyStep::WrongKey);
    let right = runtime.verify(VerifyInput::Key(typed)).await.unwrap();
    assert_eq!(right, VerifyStep::Done);
    eventually("it is trusted", || adapter.trust() == Trust::Verified).await;
    assert!(!adapter.is_locked());
    same_as_service(&store, &server).await;

    // What is sent can be read again on another device, too.
    let closed = || server.state().backed_up.len();
    let before = closed();
    let send = Command::Send {
        conversation: ROOM.into(),
        content: Content::text("from here"),
        reply_to: None,
        thread: None,
    };
    store.enqueue(send, now_ms()).unwrap();
    eventually("its key is backed up", || closed() > before).await;
    runtime.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn those_in_a_room_can_be_mentioned() {
    let fixture = fixture(false).await;
    club(&fixture.server, Value::Null);
    let set = |user: &str, content| {
        fixture
            .server
            .set(CLUB, user, "m.room.member", user, content)
    };
    set("@carol:example.org", json!({ "membership": "join" }));
    set("@dave:example.org", json!({ "membership": "leave" }));
    let runtime = fixture.runtime.as_ref().unwrap();
    let (mut members, all) = runtime.members(CLUB, "a", false).await.unwrap();
    assert!(all);
    members.sort_by(|a, b| a.id.cmp(&b.id));
    let names: Vec<_> = members.iter().map(|one| (&*one.id, &*one.name)).collect();
    let carol = ("@carol:example.org", "@carol:example.org");
    assert_eq!(names, [(ALICE, "Alice"), carol]);
    // Refused, and not a room without anybody in it.
    assert!(
        runtime
            .members("!gone:example.org", "", false)
            .await
            .is_err()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn others_see_that_one_is_writing() {
    let fixture = fixture(false).await;
    let runtime = fixture.runtime.as_ref().unwrap();
    runtime.typing(LOBBY, true).await.unwrap();
    runtime.typing(LOBBY, false).await.unwrap();
    let typed = std::mem::take(&mut fixture.server.state().typed);
    let said = |content| (LOBBY.to_string(), content);
    assert_eq!(
        typed,
        [
            said(json!({ "typing": true, "timeout": 10_000 })),
            said(json!({ "typing": false }))
        ]
    );
}

/// `bun run test:matrix` runs these on a Synapse of their own. On another
/// homeserver, with `alice`, `bob` and `carol`, whose password is `secret`:
/// `MERON_MATRIX_SERVER=http://127.0.0.1:8008 cargo test real_server -- --ignored`
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a homeserver"]
async fn two_accounts_talk_over_a_real_server() {
    let base = std::env::var("MERON_MATRIX_SERVER").unwrap();
    let accounts = [Account::new(), Account::new()];
    let stores = [accounts[0].open(), accounts[1].open()];
    let mut clients = Vec::new();
    let mut adapters: Vec<Arc<MatrixAdapter>> = Vec::new();
    for (store, name) in stores.iter().zip(["alice", "bob"]) {
        let adapter = Arc::new(MatrixAdapter::new(store.clone()));
        let answer = async |input| adapter.authenticate(input).await.unwrap();
        answer(AuthInput::Start).await;
        answer(AuthInput::Server(base.clone())).await;
        answer(AuthInput::Username(name.into())).await;
        let step = answer(AuthInput::Password("secret".into())).await;
        assert!(matches!(step, AuthStep::Done { .. }), "{step:?}");
        let session = adapter.shared.session().unwrap();
        clients.push(Client {
            network: Arc::new(Internet),
            base: session.base,
            token: Some(session.token),
        });
        adapters.push(adapter);
    }
    let mut runtimes = Vec::new();
    for (store, adapter) in stores.iter().zip(&adapters) {
        let runtime = AccountRuntime::start(store.clone(), adapter.clone());
        runtimes.push(runtime.await.unwrap());
    }
    let bob = adapters[1].identity().unwrap().unwrap();
    let request = json!({
        "preset": "private_chat", "name": "Real", "invite": [bob],
        "initial_state": [{
            "type": "m.room.encryption", "state_key": "",
            "content": { "algorithm": "m.megolm.v1.aes-sha2" },
        }],
    });
    let made = clients[0].post(&path(&["createRoom"]), &request).await;
    let room = made.unwrap()["room_id"].as_str().unwrap().to_string();
    let invited = |id: &str| {
        let all = stores[1].conversations(false).unwrap();
        all.iter()
            .any(|chat| chat.remote_id == id && chat.invited_by.is_some())
    };
    eventually("he is invited", || invited(&room)).await;
    let conversation = room.clone();
    let accepted = runtimes[1].act(Action::Accept { conversation }).await;
    assert_eq!(accepted.unwrap().as_ref(), Some(&room));

    // A space with that room in it, and a room to turn down.
    let request = json!({
        "preset": "public_chat", "name": "Space", "creation_content": { "type": "m.space" },
        "initial_state": [{
            "type": "m.space.child", "state_key": room, "content": { "via": ["localhost"] },
        }],
    });
    let made = clients[0].post(&path(&["createRoom"]), &request).await;
    let space = made.unwrap()["room_id"].as_str().unwrap().to_string();
    let joined = runtimes[1].act(Action::Join { address: space }).await;
    assert_eq!(joined.unwrap(), None);
    eventually("the room is in the space", || {
        let spaces = stores[1].containers().unwrap();
        spaces
            .iter()
            .any(|space| space.title == "Space" && space.conversations.len() == 1)
    })
    .await;
    let request = json!({ "preset": "private_chat", "name": "No", "invite": [bob] });
    let made = clients[0].post(&path(&["createRoom"]), &request).await;
    let unwanted = made.unwrap()["room_id"].as_str().unwrap().to_string();
    eventually("he is invited", || invited(&unwanted)).await;
    let conversation = unwanted.clone();
    runtimes[1]
        .act(Action::Decline {
            conversation,
            block: false,
        })
        .await
        .unwrap();
    assert!(!invited(&unwanted));
    let texts = |who: usize| -> Vec<(String, MessageState)> {
        let all = stores[who].conversations(false).unwrap();
        let Some(chat) = all.into_iter().find(|chat| chat.remote_id == room) else {
            return Vec::new();
        };
        let mut rows = stores[who].timeline(chat.id, None, 100).unwrap();
        rows.reverse();
        rows.retain(|row| row.content.notice.is_none());
        rows.into_iter()
            .map(|row| (row.content.text, row.state))
            .collect()
    };
    let shows = async |expected: &[&str]| {
        let expected: Vec<_> = expected
            .iter()
            .map(|text| (text.to_string(), MessageState::Ok))
            .collect();
        for _ in 0..300 {
            if texts(0) == expected && texts(1) == expected {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{:?}\n{:?}\n{expected:?}", texts(0), texts(1));
    };
    for who in 0..2 {
        eventually("the room is here", || {
            let all = stores[who].conversations(false).unwrap();
            all.iter()
                .any(|chat| chat.remote_id == room && chat.title == "Real")
        })
        .await;
    }
    send(&stores[0], &room, "hello");
    shows(&["hello"]).await;
    send(&stores[1], &room, "hi yourself");
    shows(&["hello", "hi yourself"]).await;

    let row = |who: usize, at: usize| {
        let all = stores[who].conversations(false).unwrap();
        let chat = all.into_iter().find(|chat| chat.remote_id == room).unwrap();
        let mut rows = stores[who].timeline(chat.id, None, 100).unwrap();
        rows.reverse();
        rows.retain(|row| row.content.notice.is_none());
        rows.remove(at)
    };
    let enqueue = |who: usize, command: Command| stores[who].enqueue(command, now_ms()).unwrap();
    let first = row(0, 0).refs[0].clone();
    let (conversation, target) = (room.clone(), first.clone());
    enqueue(
        0,
        Command::Edit {
            conversation,
            target,
            content: Content::text("hello!"),
        },
    );
    shows(&["hello!", "hi yourself"]).await;
    for added in [true, false] {
        let (conversation, target) = (room.clone(), first.clone());
        let key = "👍".into();
        enqueue(
            1,
            Command::React {
                conversation,
                target,
                key,
                added,
            },
        );
        eventually("the reaction is told", || {
            row(0, 0).reactions.is_empty() != added
        })
        .await;
    }
    let picked = accounts[0].dir.join("notes.txt");
    std::fs::write(&picked, b"some notes").unwrap();
    let media = stores[0].import_file(&picked, "notes.txt", "text/plain");
    enqueue(
        0,
        Command::Send {
            conversation: room.clone(),
            content: Content {
                media: vec![media.unwrap()],
                ..Content::text("a file")
            },
            reply_to: Some(first.clone()),
            thread: None,
        },
    );
    shows(&["hello!", "hi yourself", "a file"]).await;
    let received = row(1, 2);
    assert_eq!(received.reply_to, Some(first.clone()));
    let to = accounts[1].dir.join("received");
    let media = &received.content.media[0];
    let target = &received.refs[0];
    adapters[1]
        .download(&room, target, media, &to)
        .await
        .unwrap();
    assert_eq!(std::fs::read(&to).unwrap(), b"some notes");
    enqueue(
        1,
        Command::MarkRead {
            conversation: room.clone(),
            position: received.position,
        },
    );
    let chats = stores[0].conversations(false).unwrap();
    let chat = chats.iter().find(|chat| chat.remote_id == room).unwrap().id;
    eventually("it is read", || {
        let read = stores[0].read_marker(chat, &bob).unwrap();
        read.is_some_and(|read| read >= row(0, 2).position)
    })
    .await;
    enqueue(
        0,
        Command::Delete {
            conversation: room.clone(),
            targets: vec![first],
            for_everyone: true,
        },
    );
    shows(&["hi yourself", "a file"]).await;

    // In a thread, which he has none of but its last message.
    let root = row(0, 0).refs[0].id.clone();
    for text in ["in a thread", "still there"] {
        enqueue(
            0,
            Command::Send {
                conversation: room.clone(),
                content: Content::text(text),
                reply_to: None,
                thread: Some(root.clone()),
            },
        );
    }
    shows(&["hi yourself", "a file", "in a thread", "still there"]).await;
    assert_eq!(row(1, 3).thread, root);

    // Missed while away, more than a sync brings.
    runtimes.pop().unwrap().stop().await.unwrap();
    let before = ["hi yourself", "a file", "in a thread", "still there"];
    let mut expected: Vec<String> = before.iter().map(|text| text.to_string()).collect();
    // The server may still answer the request that was cut off, and keep that for
    // the next one.
    send(&stores[0], &room, "missed first");
    expected.push("missed first".into());
    enqueue(
        0,
        Command::Send {
            conversation: room.clone(),
            content: Content::text("missed there"),
            reply_to: None,
            thread: Some(root.clone()),
        },
    );
    expected.push("missed there".into());
    for i in 0..35 {
        expected.push(format!("missed {i}"));
        send(&stores[0], &room, &format!("missed {i}"));
    }
    for _ in 0..600 {
        if stores[0].outbox().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let runtime = AccountRuntime::start(stores[1].clone(), adapters[1].clone());
    let runtime = runtime.await.unwrap();
    let chats = stores[1].conversations(false).unwrap();
    let chat = chats.iter().find(|chat| chat.remote_id == room).unwrap().id;
    // Not the one from before he joined.
    eventually("the gap is known", || {
        let gaps = stores[1].gaps(chat).unwrap();
        gaps.iter().any(|(after, _)| *after > i64::MIN)
    })
    .await;
    let thread = || stores[1].timeline_of(chat, &root, None, 50).unwrap().len();
    assert_eq!(thread(), 3);
    runtime.load_thread(&room, &root).await.unwrap();
    assert_eq!(thread(), 4);
    while let Some((_, before)) = stores[1].gaps(chat).unwrap().pop() {
        runtime.load_history(&room, Some(before), 20).await.unwrap();
    }
    let expected: Vec<&str> = expected.iter().map(String::as_str).collect();
    shows(&expected).await;
    runtime.stop().await.unwrap();
    runtimes.pop().unwrap().stop().await.unwrap();
    for adapter in adapters {
        adapter.sign_out().await.unwrap();
        let err = adapter
            .shared
            .client()
            .unwrap()
            .1
            .get(&path(&["sync"]))
            .await;
        assert!(adapter.is_signed_out(&err.unwrap_err()));
    }
}

/// Another device of an account compares emoji with this one, both Meron's.
/// The account needs an identity, which it is given here.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a homeserver"]
async fn two_devices_compare_on_a_real_server() {
    let base = std::env::var("MERON_MATRIX_SERVER").unwrap();
    let accounts = [Account::new(), Account::new()];
    let stores = [accounts[0].open(), accounts[1].open()];
    let mut adapters: Vec<Arc<MatrixAdapter>> = Vec::new();
    for store in &stores {
        let adapter = Arc::new(MatrixAdapter::new(store.clone()));
        let answer = async |input| adapter.authenticate(input).await.unwrap();
        answer(AuthInput::Start).await;
        answer(AuthInput::Server(base.clone())).await;
        answer(AuthInput::Username("carol".into())).await;
        answer(AuthInput::Password("secret".into())).await;
        adapters.push(adapter);
    }
    let (session, client) = adapters[0].shared.client().unwrap();
    let turn = adapters[0].shared.turn(&session).await.unwrap();
    turn.settle(&client).await.unwrap();
    let made = turn.machine.bootstrap_cross_signing(true).await.unwrap();
    let to = path(&["keys", "device_signing", "upload"]);
    let keys = made.upload_signing_keys_req;
    let keys = json!({
        "master_key": keys.master_key, "self_signing_key": keys.self_signing_key,
        "user_signing_key": keys.user_signing_key,
        "auth": {
            "type": "m.login.password", "password": "secret",
            "identifier": { "type": "m.id.user", "user": "carol" },
        },
    });
    client.post(&to, &keys).await.unwrap();
    let signed = client.ask(made.upload_signatures_req).await.unwrap();
    assert!(signed.failures.is_empty(), "{:?}", signed.failures);
    turn.done();
    let mut runtimes = Vec::new();
    for (store, adapter) in stores.iter().zip(&adapters) {
        let runtime = AccountRuntime::start(store.clone(), adapter.clone());
        runtimes.push(runtime.await.unwrap());
    }
    eventually("only the first is trusted", || {
        adapters[0].trust() == Trust::Verified && adapters[1].trust() == Trust::Unverified
    })
    .await;
    runtimes[1].verify(VerifyInput::Start).await.unwrap();
    eventually("the first is asked", || adapters[0].trust() == Trust::Asked).await;
    runtimes[0].verify(VerifyInput::Start).await.unwrap();
    let mut agreed = [false; 2];
    let mut done = [false; 2];
    let mut shown: [Option<VerifyStep>; 2] = [None, None];
    for _ in 0..200 {
        for who in 0..2 {
            let step = runtimes[who].verify(VerifyInput::Poll).await.unwrap();
            assert!(!matches!(step, VerifyStep::Cancelled(_)), "{step:?}");
            done[who] |= step == VerifyStep::Done;
            if matches!(step, VerifyStep::Compare(_)) {
                shown[who] = Some(step);
            }
        }
        if let [Some(one), Some(other)] = &shown {
            assert_eq!(one, other);
            for who in 0..2 {
                if !std::mem::replace(&mut agreed[who], true) {
                    let step = runtimes[who].verify(VerifyInput::Same).await.unwrap();
                    done[who] |= step == VerifyStep::Done;
                }
            }
        }
        if done == [true; 2] && adapters[1].trust() == Trust::Verified {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(done, [true; 2]);
    assert_eq!(adapters[1].trust(), Trust::Verified);
    for runtime in runtimes {
        runtime.stop().await.unwrap();
    }
    for adapter in adapters {
        adapter.sign_out().await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rooms_are_muted_pinned_and_left() {
    let mut fixture = fixture(false).await;
    let act = async |fixture: &Fixture, action| fixture.runtime.as_ref().unwrap().act(action).await;
    let conversation = || LOBBY.to_string();
    let mute = |muted| Action::Mute {
        conversation: conversation(),
        muted,
    };
    // Made by another app, by its own name, and turned off here before.
    let about = json!([{ "kind": "event_match", "key": "room_id", "pattern": LOBBY }]);
    let rules = json!([
        { "rule_id": LOBBY, "enabled": false, "actions": [], "conditions": about },
        { "rule_id": "other", "enabled": true, "actions": [], "conditions": about },
    ]);
    fixture
        .server
        .account_data("m.push_rules", json!({ "global": { "override": rules } }));
    let muted = |fixture: &Fixture| fixture.chat(LOBBY).unwrap().muted_until > now_ms();
    eventually("it is muted", || muted(&fixture)).await;
    act(&fixture, mute(false)).await.unwrap();
    assert!(!muted(&fixture));
    act(&fixture, mute(true)).await.unwrap();
    assert!(muted(&fixture));
    let rules = fixture.server.state().account_data["m.push_rules"]
        .1
        .clone();
    let (muted_there, _) = muted_rooms(&rules);
    assert!(muted_there.contains(LOBBY));
    assert_eq!(rules["global"]["override"].as_array().unwrap().len(), 1);

    for pinned in [true, false] {
        let conversation = conversation();
        let pin = Action::Pin {
            conversation,
            pinned,
        };
        act(&fixture, pin).await.unwrap();
        assert_eq!(fixture.chat(LOBBY).unwrap().pinned, pinned);
    }

    // What syncing brings after it doesn't have it back.
    fixture.say(LOBBY, words("before"));
    fixture.shows(LOBBY, &["before"]).await;
    let leave = Action::Leave {
        conversation: conversation(),
    };
    act(&fixture, leave).await.unwrap();
    assert!(fixture.chat(LOBBY).is_none());
    fixture.say(ROOM, words("elsewhere"));
    fixture.shows(ROOM, &["elsewhere"]).await;
    assert!(fixture.chat(LOBBY).is_none());
    assert!(fixture.store.search("before", None, 5).unwrap().is_empty());

    // Back in it, with what was there. What was on its way when it is left
    // again doesn't bring it back.
    let address = "#lobby:example.org".into();
    let joined = act(&fixture, Action::Join { address }).await.unwrap();
    assert_eq!(joined.as_deref(), Some(LOBBY));
    fixture.say(LOBBY, words("again"));
    fixture.shows(LOBBY, &["before", "again"]).await;
    fixture.stop().await;
    let adapter = Arc::new(fixture.server.matrix_adapter(&fixture.store));
    let runtime = AccountRuntime::start(fixture.store.clone(), adapter.clone());
    fixture.runtime = Some(runtime.await.unwrap());
    let leaving = |agreed: bool| {
        // What comes next is an answer to this one or, if syncing is between
        // two, to the next.
        let asked = adapter.shared.asked.load(Ordering::Relaxed) + 1;
        let agreed = agreed.then_some(asked);
        adapter.shared.leaving().insert(LOBBY.into(), agreed);
    };
    // It isn't left before the server says so: that can fail.
    leaving(false);
    fixture.say(LOBBY, words("still"));
    fixture.shows(LOBBY, &["before", "again", "still"]).await;
    leaving(true);
    fixture.say(LOBBY, words("late"));
    eventually("it stays away", || fixture.chat(LOBBY).is_none()).await;
    // Joined again before syncing knew.
    let address = "#lobby:example.org".into();
    act(&fixture, Action::Join { address }).await.unwrap();
    assert!(fixture.chat(LOBBY).is_some());
    fixture.say(LOBBY, words("back"));
    let all = ["before", "again", "still", "late", "back"];
    fixture.shows(LOBBY, &all).await;
    let content = json!({ "membership": "join", "displayname": "Me" });
    // Also when it tells of joining, from before it was left.
    leaving(true);
    fixture
        .server
        .set(LOBBY, ME, "m.room.member", ME, content.clone());
    eventually("it is gone", || fixture.chat(LOBBY).is_none()).await;
    fixture.say(ROOM, words("next"));
    fixture.shows(ROOM, &["elsewhere", "next"]).await;
    assert!(fixture.chat(LOBBY).is_none());
    let join = || {
        fixture
            .server
            .set(LOBBY, ME, "m.room.member", ME, content.clone())
    };
    join();
    eventually("it is back", || fixture.chat(LOBBY).is_some()).await;
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_with_somebody_is_made_once() {
    let mut fixture = fixture(false).await;
    let write_to = async |fixture: &Fixture, who: &str| {
        let address = who.to_string();
        let runtime = fixture.runtime.as_ref().unwrap();
        runtime.act(Action::Join { address }).await
    };
    let nobody = write_to(&fixture, NOBODY).await.unwrap_err();
    assert!(nobody.to_string().contains("nobody called"), "{nobody}");
    assert!(write_to(&fixture, ME).await.is_err());

    let made = write_to(&fixture, ALICE).await.unwrap().unwrap();
    let chat = fixture.chat(&made).unwrap();
    assert!(chat.joined && chat.kind == ConversationKind::Direct);
    let asked = fixture.requests("POST createRoom");
    assert_eq!(asked[0].1["invite"], json!([ALICE]));
    // Alice's phone can read encrypted messages.
    assert_eq!(asked[0].1["initial_state"][0]["type"], "m.room.encryption");
    let ready = || fixture.chat(&made).unwrap().capabilities.send;
    eventually("it can be written in", ready).await;
    let chat = fixture.chat(&made).unwrap();
    assert_eq!(
        (&*chat.title, chat.kind),
        ("Alice", ConversationKind::Direct)
    );

    let again = write_to(&fixture, "https://matrix.to/#/@alice:example.org").await;
    assert_eq!(again.unwrap(), Some(made));
    assert_eq!(fixture.requests("POST createRoom").len(), 1);
    fixture.stop().await;
}

/// Also over a real server: see `two_accounts_talk_over_a_real_server`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a homeserver"]
async fn chats_are_made_and_changed_on_a_real_server() {
    let base = std::env::var("MERON_MATRIX_SERVER").unwrap();
    let account = Account::new();
    let store = account.open();
    let adapter = Arc::new(MatrixAdapter::new(store.clone()));
    let answer = async |input| adapter.authenticate(input).await.unwrap();
    answer(AuthInput::Start).await;
    answer(AuthInput::Server(base)).await;
    answer(AuthInput::Username("bob".into())).await;
    answer(AuthInput::Password("secret".into())).await;
    let runtime = AccountRuntime::start(store.clone(), adapter.clone());
    let runtime = runtime.await.unwrap();
    let server = adapter.shared.session().unwrap().user;
    let server = server.split_once(':').unwrap().1.to_string();
    let write_to = async |name: &str| {
        let address = format!("@{name}:{server}");
        runtime.act(Action::Join { address }).await
    };
    assert!(write_to("nobody").await.is_err());
    let conversation = write_to("carol").await.unwrap().unwrap();
    let chat = || {
        let all = store.conversations(false).unwrap();
        all.into_iter().find(|chat| chat.remote_id == conversation)
    };
    eventually("it can be written in", || {
        chat().is_some_and(|chat| chat.capabilities.send)
    })
    .await;
    // Syncing can bring it before the list of those that are.
    eventually("it is with one person", || {
        chat().is_some_and(|chat| chat.kind == ConversationKind::Direct)
    })
    .await;
    let again = write_to("carol").await.unwrap();
    assert_eq!(again.as_ref(), Some(&conversation));

    // What the server says of it is the same, by the next sync.
    let session = adapter.shared.session().unwrap();
    let (_, client) = adapter.shared.client().unwrap();
    for on in [true, false] {
        for action in [
            Action::Mute {
                conversation: conversation.clone(),
                muted: on,
            },
            Action::Pin {
                conversation: conversation.clone(),
                pinned: on,
            },
        ] {
            runtime.act(action).await.unwrap();
        }
        // A sync from before the last of them can undo it until the next.
        eventually("it is muted and pinned as asked", || {
            chat().is_some_and(|now| (now.muted_until > now_ms(), now.pinned) == (on, on))
        })
        .await;
        let rules = client.get(&path(&["pushrules", ""])).await.unwrap();
        assert_eq!(muted_rooms(&rules).0.contains(&conversation), on);
        let tags = ["user", &session.user, "rooms", &conversation, "tags"];
        let tags = client.get(&path(&tags)).await.unwrap();
        assert_eq!(!tags["tags"]["m.favourite"].is_null(), on);
    }
    let leave = conversation.clone();
    runtime
        .act(Action::Leave {
            conversation: leave,
        })
        .await
        .unwrap();
    assert!(chat().is_none());
    let leaving = || adapter.shared.leaving().contains_key(&conversation);
    eventually("syncing knows", || !leaving()).await;
    assert!(chat().is_none());
    // Not the one that was left.
    let another = write_to("carol").await.unwrap().unwrap();
    assert_ne!(another, conversation);
    let leave = Action::Leave {
        conversation: another,
    };
    runtime.act(leave).await.unwrap();
    runtime.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn people_and_rooms_have_pictures() {
    let mut fixture = signed_in(false);
    let server = fixture.server.clone();
    server.account_data("m.direct", json!({ ALICE: [ROOM] }));
    let at = |id: &str| format!("mxc://example.org/{id}");
    server.set(LOBBY, ALICE, "m.room.name", "", json!({ "name": "Lobby" }));
    let shown = server.set(
        LOBBY,
        ALICE,
        "m.room.avatar",
        "",
        json!({ "url": at("m6") }),
    );
    let member = json!({
        "membership": "join", "displayname": "Alice", "avatar_url": at("m5"),
    });
    for room in [ROOM, LOBBY] {
        server.set(room, ALICE, "m.room.member", ALICE, member.clone());
    }
    for (id, image) in [("m5", b"face"), ("m6", b"room")] {
        server.state().media.insert(id.into(), image.to_vec());
    }
    server.state().avatars.insert(ALICE.into(), at("m5"));
    fixture.start().await;
    let source = |of: &str| fixture.store.picture_source(of).unwrap().0;
    assert_eq!(source(ALICE), Some(at("m5")));
    assert_eq!(source(LOBBY), Some(at("m6")));
    // It has none, but that of the other person.
    assert_eq!(source(ROOM), None);

    let adapter = server.adapter(&fixture.store);
    let new = |id: &str, image: &[u8]| Picture::New {
        id: at(id),
        image: image.to_vec(),
    };
    for source in [Some(at("m6")), None] {
        let found = adapter.picture_of(LOBBY, source.as_deref(), "").await;
        assert_eq!(found.unwrap(), new("m6", b"room"));
    }
    let found = adapter.picture_of(ROOM, None, "").await.unwrap();
    assert_eq!(found, new("m5", b"face"));
    let found = adapter.picture_of(ALICE, None, &at("m5")).await.unwrap();
    assert_eq!(found, Picture::Same);

    // An invitation can say anything of anybody.
    let forged = json!({
        "membership": "join", "displayname": "Alice", "avatar_url": at("forged"),
    });
    server.set(CLUB, ALICE, "m.room.member", ALICE, forged);
    server.invite(CLUB, false);
    eventually("the invitation is here", || fixture.chat(CLUB).is_some()).await;
    assert_eq!(source(ALICE), Some(at("m5")));

    // While the chat's is looked up, theirs can become another.
    let version = || fixture.store.picture_version(ROOM).unwrap();
    let before = version();
    let mut hat = member.clone();
    hat["avatar_url"] = json!(at("m9"));
    server.set(ROOM, ALICE, "m.room.member", ALICE, hat);
    eventually("it is another", || source(ALICE) == Some(at("m9"))).await;
    assert_ne!(version(), before);

    // Another one is that of the chat with them too.
    fixture
        .store
        .keep_picture(
            ROOM,
            None,
            fixture.store.picture_version(ROOM).unwrap(),
            new("m5", b"face"),
        )
        .unwrap();
    assert_eq!(source(ROOM), Some(at("m5")));
    let mut member = member;
    member["avatar_url"] = json!(at("m7"));
    server.state().media.insert("m7".into(), b"hats".to_vec());
    server.set(ROOM, ALICE, "m.room.member", ALICE, member);
    eventually("it is another", || source(ALICE) == Some(at("m7"))).await;
    assert_eq!(source(ROOM), None);
    // As the room says, whatever the profile does.
    let found = adapter.picture_of(ROOM, None, "").await.unwrap();
    assert_eq!(found, new("m7", b"hats"));

    // It isn't once the chat is with somebody else.
    fixture
        .store
        .keep_picture(
            ROOM,
            None,
            fixture.store.picture_version(ROOM).unwrap(),
            new("m7", b"hats"),
        )
        .unwrap();
    assert_eq!(source(ROOM), Some(at("m7")));
    server.account_data("m.direct", json!({ "@carol:example.org": [ROOM] }));
    eventually("it is looked up again", || source(ROOM).is_none()).await;

    // A picture can be taken back like a message.
    server.redact(LOBBY, ALICE, &shown);
    eventually("it is gone", || source(LOBBY).is_none()).await;

    // One that is no address isn't one to try.
    for wrong in [
        "mxc://example.org",
        "mxc://example.org/",
        "https://example.org/a",
    ] {
        assert_eq!(super::convert::picture_url(&json!(wrong)), "");
    }

    // One that is gone won't come back by asking.
    let found = adapter.picture_of(ALICE, Some(&at("gone")), "").await;
    assert_eq!(found.unwrap(), new("gone", b""));
    fixture.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn links_say_where_they_lead() {
    let url = "https://example.org/garden";
    let asked = |fixture: &Fixture| fixture.requests("GET media/preview_url").len();
    for encrypted in [false, true] {
        let mut fixture = fixture(encrypted).await;
        let page = json!({
            "og:title": "Garden", "og:image": "mxc://example.org/m7", "matrix:image:size": 8,
        });
        fixture.server.state().pages.insert(url.into(), page);
        let target = fixture.say(ROOM, words(url));
        fixture.shows(ROOM, &[url]).await;
        // Known from the message alone, whatever is known of the room.
        let came = fixture.messages(ROOM).remove(0).content.preview;
        assert_eq!(came.is_some(), encrypted);
        let adapter = fixture.server.adapter(&fixture.store);
        let found = adapter.preview(ROOM, &target, url).await.unwrap();
        // The server isn't to know what is written in an encrypted room.
        assert_eq!(found.is_some(), !encrypted);
        assert_eq!(asked(&fixture), usize::from(!encrypted));
        if let Some(found) = found {
            assert_eq!(found.title, "Garden");
            let picture = found.picture.unwrap();
            assert_eq!(picture.size, 8);
            // Nobody asks for it, so it can't be as large as it likes.
            let to = fixture.store.new_download().unwrap();
            let is = |size| {
                let media = &mut fixture.server.state().media;
                media.insert("m7".into(), vec![1; size]);
            };
            is(8);
            adapter
                .download(ROOM, &target, &picture, &to)
                .await
                .unwrap();
            is((10 << 20) + 1);
            let large = adapter.download(ROOM, &target, &picture, &to).await;
            large.unwrap_err();
            let other = "https://example.org/nothing";
            assert_eq!(adapter.preview(ROOM, &target, other).await.unwrap(), None);
        }
        fixture.stop().await;
    }
}

/// Some apps say what is behind a link, which works in encrypted rooms too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sender_can_say_where_a_link_leads() {
    let mut fixture = fixture(true).await;
    let url = "https://example.org/garden";
    let sent = |matched: &str| {
        json!({
            "msgtype": "m.text", "body": url,
            "com.beeper.linkpreviews": [{
                "matched_url": matched, "og:title": "Garden",
                "beeper:image:encryption": { "url": "mxc://example.org/m8" },
            }],
        })
    };
    fixture.say(ROOM, sent(url));
    fixture.say(ROOM, sent("https://other.example/"));
    fixture.shows(ROOM, &[url, url]).await;
    let messages = fixture.messages(ROOM);
    let preview = |at: usize| messages[at].content.preview.clone().unwrap();
    assert_eq!(preview(0).title, "Garden");
    assert!(preview(0).picture.unwrap().source.contains("m8"));
    assert!(!preview(1).says_any());
    fixture.stop().await;
}
