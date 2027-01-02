use grammers_tl_types as tl;
use grammers_tl_types::{Deserializable, Identifiable, Serializable};
use std::sync::Arc;
use std::time::Duration;
use tl::functions as f;

use super::convert::{Converter, entities};
use super::history::DIALOGS_JOB;
use super::session::{Peers, StoreSession, set_self_id};
use super::test_server::*;
use super::{ApiCredentials, TelegramAdapter};
use crate::chat::adapter::*;
use crate::chat::conformance::*;
use crate::chat::model::*;
use crate::chat::runtime::{AccountRuntime, now_ms};
use crate::chat::store::ChatStore;

const QUEUE: usize = 1000;

fn sink(store: &Arc<ChatStore>) -> Sink {
    Sink {
        store: store.clone(),
        generation: store.begin_run().unwrap(),
    }
}

/// Run syncing alone, until it has nothing left to do.
async fn sync(adapter: &TelegramAdapter, sink: &Sink) {
    let checkpoint = sink.store.checkpoint().unwrap();
    let run = adapter.run(checkpoint, sink.clone());
    if let Ok(stopped) = tokio::time::timeout(Duration::from_millis(300), run).await {
        panic!("syncing stopped: {:?}", stopped.err());
    }
}

fn gaps(store: &ChatStore, conversation: &str) -> Vec<(i64, i64)> {
    let conversations = store.conversations(false).unwrap();
    let found = conversations
        .iter()
        .find(|c| c.remote_id == conversation)
        .unwrap();
    store.gaps(found.id).unwrap()
}

fn dialogs_job() -> RecoveryJob {
    RecoveryJob {
        key: DIALOGS_JOB.into(),
        payload: Vec::new(),
    }
}

/// An account that has seen one message in `room`.
async fn synced(server: &Arc<Server>, room: &str) -> (Account, Arc<ChatStore>) {
    let account = Account::new();
    let store = account.open();
    server.sign_in(&store);
    server.say(room, "first");
    let sink = sink(&store);
    let adapter = server.connect(&store, QUEUE);
    sync(&adapter, &sink).await;
    assert_eq!(stored(&store), server.contents());
    // It could have been the first of many.
    assert_eq!(gaps(&store, room), [(i64::MIN, 1)]);
    adapter.load_history(room, Some(1), 10, sink).await.unwrap();
    assert_eq!(gaps(&store, room), []);
    (account, store)
}

/// The next message can arrive before the chat list is read again, and must
/// not make it look as if nothing was missed.
#[tokio::test]
async fn a_hole_is_still_known_after_newer_messages_arrive() {
    for room in ["u5", "g100", "c100"] {
        let server = Server::new("u");
        let (_account, store) = synced(&server, room).await;
        for i in 0..10 {
            server.say(room, &format!("missed {i}"));
        }
        server.forget_updates();
        let sink = sink(&store);
        let adapter = server.connect(&store, QUEUE);
        let later = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            server.say(room, "after");
        };
        tokio::join!(sync(&adapter, &sink), later);
        let newest = stored(&store)[room].last().unwrap().clone();
        assert_eq!(newest, (12, "after".to_string()), "{room}");
        assert_eq!(gaps(&store, room)[0].0, 1, "{room}");
        if room != "c100" {
            // A channel's answer comes with its newest messages instead.
            adapter.recover(dialogs_job(), sink.clone()).await.unwrap();
            assert_eq!(gaps(&store, room), [(1, 12)], "{room}");
        }
        assert_eq!(store.next_job(i64::MAX).unwrap(), None);
    }
}

/// The outbox doesn't wait for syncing to catch up, and what it sent is newer
/// than what is still missing.
#[tokio::test]
async fn a_hole_is_still_known_after_sending() {
    for room in ["u5", "g100", "c100"] {
        let server = Server::new("u");
        let (_account, store) = synced(&server, room).await;
        for i in 0..10 {
            server.say(room, &format!("missed {i}"));
        }
        server.forget_updates();
        let adapter = server.connect(&store, QUEUE);
        send(&store, room, "from here");
        let entry = store.next_send(now_ms()).unwrap().unwrap();
        let prepared = adapter.prepare(&entry.txn, entry.command).unwrap();
        store.mark_sending(entry.id, &prepared).unwrap();
        let outcome = adapter.execute(&prepared).await.unwrap();
        store.finish_send(entry.id, &outcome, now_ms()).unwrap();
        server.forget_updates();
        let sink = sink(&store);
        sync(&adapter, &sink).await;
        if room != "c100" {
            adapter.recover(dialogs_job(), sink.clone()).await.unwrap();
        }
        let gaps = gaps(&store, room);
        assert_eq!((gaps.len(), gaps[0].0), (1, 1), "{room}");
        adapter
            .load_history(room, Some(gaps[0].1), 20, sink)
            .await
            .unwrap();
        assert_eq!(stored(&store), server.contents(), "{room}");
    }
}

/// Asking with it again would stop all syncing, each time.
#[tokio::test]
async fn a_channel_with_a_bad_position_is_looked_up() {
    let server = Server::new("c");
    let (_account, store) = synced(&server, "c100").await;
    server.say("c100", "missed");
    server.say("c101", "hello");
    let bad = rpc_error(400, "PERSISTENT_TIMESTAMP_INVALID");
    server.answer::<f::updates::GetChannelDifference>(Err(bad));
    let sink = sink(&store);
    let adapter = server.connect(&store, QUEUE);
    sync(&adapter, &sink).await;
    adapter.recover(dialogs_job(), sink).await.unwrap();
    assert_eq!(stored(&store), server.contents());
}

#[tokio::test]
async fn one_reaction_is_changed_among_several() {
    let server = Server::new("u");
    let (_account, store) = synced(&server, "u5").await;
    let adapter = server.connect(&store, QUEUE);
    let target = RemoteRef::new("", "1");
    let totals = ["👍", "❤️", "🎉"].map(|key| ReactionTotal {
        key: key.into(),
        count: 1,
        mine: key != "🎉",
    });
    let batch = ChangeBatch::new(vec![Change::ReactionTotals {
        target: target.clone(),
        totals: totals.into(),
        mine_known: true,
    }]);
    sink(&store).commit(batch).await.unwrap();
    let react = async |key: &str, added| {
        let command = Command::React {
            conversation: "u5".into(),
            target: target.clone(),
            key: key.into(),
            added,
        };
        let txn = "00000000000000ff0000000000000000";
        let prepared = adapter.prepare(txn, command).unwrap();
        adapter.execute(&prepared).await.unwrap()
    };
    let sent = || {
        let request = server
            .requests::<f::messages::SendReaction>()
            .pop()
            .unwrap();
        let reactions = request.reaction.unwrap().into_iter();
        reactions
            .map(|reaction| match reaction {
                tl::enums::Reaction::Emoji(emoji) => emoji.emoticon,
                other => panic!("{other:?}"),
            })
            .collect::<Vec<_>>()
    };
    // The answer has what is left, which the next one goes on from.
    let left = tl::types::UpdateMessageReactions {
        peer: peer("u5"),
        msg_id: 1,
        top_msg_id: None,
        saved_peer_id: None,
        reactions: tl::types::MessageReactions {
            min: false,
            can_see_list: false,
            reactions_as_tags: false,
            results: vec![
                tl::types::ReactionCount {
                    chosen_order: Some(0),
                    reaction: super::convert::reaction("❤️"),
                    count: 1,
                }
                .into(),
            ],
            recent_reactions: None,
            top_reactors: None,
        }
        .into(),
    };
    let left = tl::enums::Updates::from(tl::types::UpdateShort {
        update: left.into(),
        date: 1,
    });
    server.answer::<f::messages::SendReaction>(Ok(left.to_bytes()));
    let answer = react("👍", false).await;
    assert_eq!(sent(), ["❤️"]);
    let command = Command::React {
        conversation: "u5".into(),
        target: target.clone(),
        key: "👍".into(),
        added: false,
    };
    store.enqueue(command, 0).unwrap();
    let entry = store.next_send(0).unwrap().unwrap();
    store.finish_send(entry.id, &answer, 0).unwrap();
    react("🎉", true).await;
    assert_eq!(sent(), ["❤️", "🎉"]);
    // Without a subscription there is one, and a new one replaces it.
    server.answer::<f::messages::SendReaction>(Err(rpc_error(400, "REACTIONS_TOO_MANY")));
    react("🎉", true).await;
    assert_eq!(sent(), ["🎉"]);
    // Few emoji can be one, which is said in words.
    server.answer::<f::messages::SendReaction>(Err(rpc_error(400, "REACTION_INVALID")));
    let Outcome::Rejected(reason) = react("🚣", true).await else {
        panic!("not refused");
    };
    assert!(reason.contains("this emoji"), "{reason}");
}

#[tokio::test]
async fn a_sent_message_disappears_when_its_chat_says_so() {
    let server = Server::new("u");
    let (_account, store) = synced(&server, "u5").await;
    let adapter = server.connect(&store, QUEUE);
    let sent = tl::types::UpdateShortSentMessage {
        out: true,
        id: 2,
        pts: 3,
        pts_count: 1,
        date: 100,
        media: None,
        entities: None,
        ttl_period: Some(60),
    };
    server.answer::<f::messages::SendMessage>(Ok(tl::enums::Updates::from(sent).to_bytes()));
    let command = Command::Send {
        conversation: "u5".into(),
        content: Content::text("hi"),
        reply_to: None,
        thread: None,
    };
    let txn = "00000000000000ff0000000000000000";
    let prepared = adapter.prepare(txn, command).unwrap();
    let Outcome::Confirmed(receipt) = adapter.execute(&prepared).await.unwrap() else {
        panic!("not sent");
    };
    assert_eq!(receipt.expires_at, Some(160_000));
}

/// Neither for the others, nor for good.
#[tokio::test]
async fn a_channel_told_to_wait_holds_up_nothing_else() {
    let server = Server::new("c");
    let (_account, store) = synced(&server, "c100").await;
    server.say("c100", "in a while");
    server.say("c101", "at once");
    server.say("u5", "at once too");
    server.answer::<f::updates::GetChannelDifference>(Err(rpc_error(420, "FLOOD_WAIT_1")));
    let sink = sink(&store);
    let adapter = server.connect(&store, QUEUE);
    sync(&adapter, &sink).await;
    let waiting = stored(&store);
    assert_eq!(waiting["c100"].len(), 1);
    assert_eq!((waiting["c101"].len(), waiting["u5"].len()), (1, 1));

    // The wait outlives the run, and doesn't begin again with it.
    let asked = server.requests::<f::updates::GetChannelDifference>().len();
    let run = adapter.run(store.checkpoint().unwrap(), sink.clone());
    let _ = tokio::time::timeout(Duration::from_millis(200), run).await;
    let since: Vec<_> = server
        .requests::<f::updates::GetChannelDifference>()
        .split_off(asked)
        .into_iter()
        .map(|request| match request.channel {
            tl::enums::InputChannel::Channel(channel) => channel.channel_id,
            other => panic!("{other:?}"),
        })
        .collect();
    assert!(!since.contains(&100), "{since:?}");

    server.say("c100", "more");
    let run = adapter.run(store.checkpoint().unwrap(), sink);
    let _ = tokio::time::timeout(Duration::from_millis(1500), run).await;
    assert_eq!(stored(&store), server.contents());
}

/// Messages can also arrive before the account's first chat list.
#[tokio::test]
async fn history_before_the_first_live_message_is_known_to_be_missing() {
    let server = Server::new("u");
    server.say("u5", "before signing in");
    let account = Account::new();
    let store = account.open();
    set_self_id(&store, ME).unwrap();
    let sink = sink(&store);
    let adapter = server.connect(&store, QUEUE);
    let later = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        server.say("u5", "live");
    };
    tokio::join!(sync(&adapter, &sink), later);
    assert_eq!(gaps(&store, "u5"), [(i64::MIN, 2)]);
    adapter.recover(dialogs_job(), sink).await.unwrap();
    assert_eq!(gaps(&store, "u5"), [(i64::MIN, 2)]);
}

#[tokio::test]
async fn the_chat_list_is_read_once_more_after_an_update_of_meron() {
    let server = Server::new("u");
    let (_account, store) = synced(&server, "c100").await;
    let sink = sink(&store);
    let adapter = server.connect(&store, QUEUE);
    adapter.recover(dialogs_job(), sink.clone()).await.unwrap();
    sync(&adapter, &sink).await;
    assert_eq!(store.next_job(i64::MAX).unwrap(), None);

    // As older versions left it.
    let saved = store.checkpoint().unwrap().unwrap();
    let mut saved: serde_json::Value = serde_json::from_slice(&saved).unwrap();
    saved.as_object_mut().unwrap().remove("chats_version");
    let old = ChangeBatch::default().checkpoint(serde_json::to_vec(&saved).unwrap());
    sink.commit(old).await.unwrap();
    sync(&adapter, &sink).await;
    assert_eq!(store.next_job(i64::MAX).unwrap(), Some(dialogs_job()));
    let forgotten = Change::ConversationUpdated(ConversationPatch {
        capabilities: Some(Capabilities::default()),
        ..ConversationPatch::new("c100")
    });
    sink.commit(ChangeBatch::new(vec![forgotten]))
        .await
        .unwrap();
    let edits_always = || row(&store, "c100").unwrap().capabilities.edit_always;
    assert!(!edits_always());
    adapter.recover(dialogs_job(), sink.clone()).await.unwrap();
    assert!(edits_always());
    sync(&adapter, &sink).await;
    assert_eq!(store.next_job(i64::MAX).unwrap(), None);
}

#[tokio::test]
async fn a_job_recorded_again_while_it_runs_is_not_finished() {
    let server = Server::new("u");
    let (_account, store) = synced(&server, "u5").await;
    let sink = sink(&store);
    let batch = ChangeBatch {
        jobs: vec![dialogs_job()],
        ..ChangeBatch::default()
    };
    sink.commit(batch).await.unwrap();
    let adapter = Arc::new(server.connect(&store, QUEUE));
    let missing = adapter.clone();
    server.state().meanwhile = Some((
        f::messages::GetDialogs::CONSTRUCTOR_ID,
        Box::new(move || *missing.missed.try_lock().unwrap() += 1),
    ));
    adapter.recover(dialogs_job(), sink.clone()).await.unwrap();
    assert_eq!(store.next_job(i64::MAX).unwrap(), Some(dialogs_job()));
    adapter.recover(dialogs_job(), sink).await.unwrap();
    assert_eq!(store.next_job(i64::MAX).unwrap(), None);
}

/// The adapter outlives a failed run, and so does what it learned meanwhile.
#[tokio::test]
async fn an_access_hash_is_stored_even_if_that_fails_at_first() {
    use std::sync::atomic::Ordering;
    let server = Server::new("u");
    let account = Account::new();
    let store = account.open();
    server.sign_in(&store);
    let me = Peers::load(&store).unwrap();
    assert_eq!(me.hash("u1"), None);
    server.say("u5", "hi");
    let sink = sink(&store);
    let adapter = server.connect(&store, QUEUE);
    store.fail_after.store(2, Ordering::SeqCst);
    let checkpoint = store.checkpoint().unwrap();
    adapter.run(checkpoint, sink.clone()).await.unwrap_err();
    store.fail_after.store(i64::MAX, Ordering::SeqCst);
    sync(&adapter, &sink).await;
    assert_eq!(Peers::load(&store).unwrap().hash("u1"), Some(1000));
}

#[tokio::test]
async fn a_full_queue_starts_over_and_loses_nothing() {
    let server = Server::new("u");
    let (_account, store) = synced(&server, "u5").await;
    let sink = sink(&store);
    let adapter = Arc::new(server.connect(&store, 4));
    // Arrive while the difference is on its way, more than fit.
    let sender = server.clone();
    server.state().meanwhile = Some((
        f::updates::GetDifference::CONSTRUCTOR_ID,
        Box::new(move || {
            for i in 0..10 {
                sender.say("u5", &format!("fast {i}"));
            }
        }),
    ));
    let checkpoint = store.checkpoint().unwrap();
    let stopped = adapter.run(checkpoint, sink.clone()).await;
    assert!(stopped.unwrap_err().to_string().contains("starting over"));
    sync(&adapter, &sink).await;
    assert_eq!(stored(&store), server.contents());
}

/// `updateChannelTooLong` names the channel's newest position. Going on from
/// there would skip everything before it.
#[tokio::test]
async fn a_channel_that_moved_ahead_is_caught_up_from_where_it_was() {
    let server = Server::new("c");
    let (_account, store) = synced(&server, "c100").await;
    let sink = sink(&store);
    let adapter = server.connect(&store, QUEUE);
    let too_long = |channel_id, pts| {
        let update = tl::types::UpdateChannelTooLong {
            channel_id,
            pts: Some(pts),
        };
        tl::enums::Updates::from(tl::types::UpdateShort {
            update: update.into(),
            date: 1,
        })
    };
    let ahead = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        server.state().quiet = true;
        for i in 0..5 {
            server.say("c100", &format!("unannounced {i}"));
        }
        server.state().quiet = false;
        server.state().deliver(too_long(100, 7));
    };
    tokio::join!(sync(&adapter, &sink), ahead);
    assert_eq!(stored(&store), server.contents());
    assert_eq!(store.next_job(i64::MAX).unwrap(), None);

    // One Meron has no position for is looked up in the chat list.
    let unknown = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        server.state().deliver(too_long(555, 9));
    };
    tokio::join!(sync(&adapter, &sink), unknown);
    assert_eq!(store.next_job(i64::MAX).unwrap(), Some(dialogs_job()));
}

#[tokio::test]
async fn a_channel_that_is_gone_does_not_stop_the_others() {
    let server = Server::new("c");
    let (_account, store) = synced(&server, "c100").await;
    server.say("c101", "hello");
    server.answer::<f::updates::GetChannelDifference>(Err(rpc_error(400, "CHANNEL_PRIVATE")));
    let sink = sink(&store);
    sync(&server.connect(&store, QUEUE), &sink).await;
    assert_eq!(stored(&store), server.contents());
}

/// Short updates come without the people in them.
#[tokio::test]
async fn somebody_new_is_looked_up() {
    let server = Server::new("u");
    let account = Account::new();
    let store = account.open();
    set_self_id(&store, ME).unwrap();
    let sink = sink(&store);
    let adapter = server.connect(&store, QUEUE);
    let write = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        server.state().quiet = true;
        server.say("u5", "it's me");
        server.state().quiet = false;
        let text = "it's me".to_string().to_bytes();
        let numbers = [2i32, 1, 1].map(|n| n.to_bytes()).concat();
        let short = [
            0u32.to_bytes(),
            1i32.to_bytes(),
            GRACE.to_bytes(),
            text,
            numbers,
        ];
        let short = tl::types::UpdateShortMessage::from_bytes(&short.concat()).unwrap();
        server.state().deliver(short.into());
    };
    tokio::join!(sync(&adapter, &sink), write);
    let conversations = store.conversations(false).unwrap();
    assert_eq!(conversations[0].title, "Grace");
    assert_eq!(stored(&store), server.contents());
}

/// The answer to a send is lost with the process, and the message then comes
/// back without saying which send it was. The same words from another device
/// must not be taken for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_whose_answer_was_lost_finds_its_message() {
    for room in ["u5", "g100", "c100"] {
        for arrived in [true, false] {
            let server = Server::new("u");
            let account = Account::new();
            let local = {
                let store = account.open();
                server.sign_in(&store);
                server.say(room, "hi");
                server.say_as_me(room, "ok");
                sync(&server.connect(&store, QUEUE), &sink(&store)).await;
                let local = send(&store, room, "ok");
                let entry = store.next_send(now_ms()).unwrap().unwrap();
                let adapter = server.connect(&store, QUEUE);
                let prepared = adapter.prepare(&entry.txn, entry.command).unwrap();
                store.mark_sending(entry.id, &prepared).unwrap();
                if arrived {
                    server.fail_next_send(SendFault::LostAnswer);
                    adapter.execute(&prepared).await.unwrap_err();
                }
                local
            };
            let store = account.open();
            let runtime = AccountRuntime::start(store.clone(), server.adapter(&store))
                .await
                .unwrap();
            same_as_service(&store, &server).await;
            let texts: Vec<_> = stored(&store)[room].clone();
            assert_eq!(
                texts,
                [(1, "hi".into()), (2, "ok".into()), (3, "ok".into())]
            );
            let id = store.conversations(false).unwrap()[0].id;
            let newest = store.timeline(id, None, 1).unwrap().remove(0);
            assert_eq!((newest.id, newest.position), (local, 3));
            runtime.stop().await.unwrap();
        }
    }
}

/// The message is found behind however many came since, and if it is gone the
/// user gets to decide.
#[tokio::test]
async fn a_send_that_arrived_long_ago_is_settled() {
    for deleted in [false, true] {
        let server = Server::new("u");
        let (_account, store) = synced(&server, "u5").await;
        let adapter = server.connect(&store, QUEUE);
        let command = Command::Send {
            conversation: "u5".into(),
            content: Content::text("ok "),
            reply_to: None,
            thread: None,
        };
        let txn = "00000000000000ff0000000000000000";
        let prepared = adapter.prepare(txn, command).unwrap();
        server.fail_next_send(SendFault::LostAnswer);
        adapter.execute(&prepared).await.unwrap_err();
        for i in 0..150 {
            server.say("u5", &format!("since {i}"));
        }
        if deleted {
            server.delete(&RemoteRef::new("", "2"));
        }
        let outcome = adapter.execute(&prepared).await.unwrap();
        if deleted {
            assert!(matches!(outcome, Outcome::Rejected(_)), "{outcome:?}");
        } else {
            let Outcome::Confirmed(receipt) = outcome else {
                panic!("{outcome:?}");
            };
            assert_eq!(receipt.position, Some(2));
        }
    }
}

#[tokio::test]
async fn being_told_to_wait_is_not_a_failure() {
    let server = Server::new("u");
    let (_account, store) = synced(&server, "u5").await;
    let adapter = server.connect(&store, QUEUE);
    let prepare = |command| {
        let txn = "00000000000000ff0000000000000000";
        adapter.prepare(txn, command).unwrap()
    };
    let command = Command::Send {
        conversation: "u5".into(),
        content: Content::text("hi"),
        reply_to: Some(RemoteRef::new("", "1")),
        thread: None,
    };
    server.answer::<f::messages::SendMessage>(Err(rpc_error(420, "FLOOD_WAIT_31")));
    let outcome = adapter.execute(&prepare(command)).await.unwrap();
    assert_eq!(outcome, Outcome::RetryAfter(31_000));
    let sent = server.requests::<f::messages::SendMessage>().remove(0);
    assert_eq!(sent.random_id, 255);
    assert!(!sent.clear_draft);
    let Some(tl::enums::InputReplyTo::Message(reply)) = sent.reply_to else {
        panic!("not a reply");
    };
    assert_eq!(reply.reply_to_msg_id, 1);

    let edit = Command::Edit {
        conversation: "u5".into(),
        target: RemoteRef::new("", "1"),
        content: Content::text("hi"),
    };
    server.answer::<f::messages::EditMessage>(Err(rpc_error(400, "MESSAGE_NOT_MODIFIED")));
    let outcome = adapter.execute(&prepare(edit.clone())).await.unwrap();
    assert_eq!(outcome, Outcome::Confirmed(Receipt::default()));
    server.answer::<f::messages::EditMessage>(Err(rpc_error(400, "MESSAGE_EDIT_TIME_EXPIRED")));
    let outcome = adapter.execute(&prepare(edit)).await.unwrap();
    let reason = "Telegram messages can only be edited for 48 hours";
    assert_eq!(outcome, Outcome::Rejected(reason.into()));

    // Signed out from another device: it must not wait forever.
    let read = Command::MarkRead {
        conversation: "u5".into(),
        position: 1,
    };
    server.answer::<f::messages::ReadHistory>(Err(rpc_error(401, "SESSION_REVOKED")));
    let outcome = adapter.execute(&prepare(read)).await.unwrap();
    assert_eq!(outcome, Outcome::Rejected("SESSION_REVOKED".into()));

    // Which is not the same as being offline.
    let signed_out = |err: grammers_mtsender::InvocationError| adapter.is_signed_out(&err.into());
    assert!(signed_out(rpc_error(401, "SESSION_REVOKED")));
    assert!(!signed_out(rpc_error(500, "INTERNAL")));
    assert!(!signed_out(grammers_mtsender::InvocationError::Dropped(
        "offline"
    )));

    let unknown = Command::MarkRead {
        conversation: "u99".into(),
        position: 1,
    };
    let outcome = adapter.execute(&prepare(unknown)).await.unwrap();
    assert_eq!(outcome, Outcome::Rejected("PEER_ID_INVALID".into()));
}

#[tokio::test]
async fn those_who_may_pin_or_edit_have_no_time_limit() {
    let server = Server::new("u");
    let (_account, store) = synced(&server, "u5").await;
    let adapter = server.connect(&store, QUEUE);
    let always = |change: &dyn Fn(&mut tl::types::Channel)| {
        let mut room = channel(100, "Room");
        change(&mut room);
        let mut converter = Converter::new(ME, &adapter.peers);
        converter.chats(vec![room.into()]);
        let found = converter.batch.changes.into_iter().find_map(|change| {
            let Change::Conversation(patch) = change else {
                return None;
            };
            patch.capabilities
        });
        found.unwrap().edit_always
    };
    let no_pins = |room: &mut tl::types::Channel| {
        let mut rights: tl::types::ChatBannedRights = bare(&[no_flags(), 0i32.to_bytes()]);
        rights.pin_messages = true;
        room.default_banned_rights = Some(rights.into());
    };
    assert!(always(&|_| {}));
    assert!(!always(&no_pins));
    assert!(always(&|room| {
        no_pins(room);
        room.creator = true;
    }));
    let broadcast = |room: &mut tl::types::Channel| {
        room.megagroup = false;
        room.broadcast = true;
    };
    assert!(!always(&broadcast));
    assert!(always(&|room| {
        broadcast(room);
        let mut rights: tl::types::ChatAdminRights = bare(&[no_flags()]);
        rights.edit_messages = true;
        room.admin_rights = Some(rights.into());
    }));
}

fn authorization() -> tl::enums::auth::Authorization {
    tl::types::auth::Authorization {
        setup_password_required: false,
        otherwise_relogin_days: None,
        tmp_sessions: None,
        future_auth_token: None,
        user: user(ME, "Ada").into(),
    }
    .into()
}

fn done() -> AuthStep {
    AuthStep::Done {
        remote_id: "u1".into(),
        name: "Ada".into(),
    }
}

const SAFE_PRIME: &str = "\
     c71caeb9c6b1c9048e6c522f70f13f73980d40238e3e21c14934d037563d930f48198a0aa7c14058\
     229493d22530f4dbfa336f6e0ac925139543aed44cce7c3720fd51f69458705ac68cd4fe6b6b13ab\
     dc9746512969328454f18faf8c595f642477fe96bb2a941d5bcd1d4ac8cc49880708fa9b378e3c4f\
     3a9060bee67cf9a4a4a695811051907e162753b56b0f6b410dba74d8a84b2a14b3144e0ef1284754\
     fd17ed950d5965b4b9dd46582db1178d169c6bc465b0d6ff9ca3928fef5b9ae4e418fc15e83ebea0\
     f87fa9ff5eed70050ded2849f47bf959d956850ce929851f0d8115f635b105ee2e4e15d04b2454bf\
     6f4fadf034b10403119cd8e3b92fcc5b";

fn password() -> Vec<u8> {
    use tl::types as t;
    let algorithm = t::PasswordKdfAlgoSha256Sha256Pbkdf2Hmacsha512iter100000Sha256ModPow {
        salt1: vec![1; 40],
        salt2: vec![2; 16],
        g: 3,
        p: (0..256)
            .map(|i| u8::from_str_radix(&SAFE_PRIME[2 * i..2 * i + 2], 16).unwrap())
            .collect(),
    };
    tl::enums::account::Password::from(t::account::Password {
        has_recovery: false,
        has_secure_values: false,
        has_password: true,
        current_algo: Some(algorithm.into()),
        srp_b: Some(vec![5; 256]),
        srp_id: Some(77),
        hint: Some("a tree".into()),
        email_unconfirmed_pattern: None,
        new_algo: tl::enums::PasswordKdfAlgo::Unknown,
        new_secure_algo: tl::enums::SecurePasswordKdfAlgo::Unknown,
        secure_random: Vec::new(),
        pending_reset_date: None,
        login_email_pattern: None,
    })
    .to_bytes()
}

#[tokio::test]
async fn signing_in_with_a_code_and_a_password() {
    let server = Server::new("u");
    let account = Account::new();
    let store = account.open();
    let adapter = server.connect(&store, QUEUE);
    let step = adapter.authenticate(AuthInput::Start).await.unwrap();
    assert_eq!(step, AuthStep::Phone);
    assert!(
        adapter
            .authenticate(AuthInput::Code("1".into()))
            .await
            .is_err()
    );

    server.answer::<f::auth::SendCode>(Err(rpc_error(303, "PHONE_MIGRATE_4")));
    let code = tl::types::auth::SentCode {
        r#type: tl::types::auth::SentCodeTypeApp { length: 5 }.into(),
        phone_code_hash: "code hash".into(),
        next_type: None,
        timeout: None,
    };
    server.answer::<f::auth::SendCode>(Ok(tl::enums::auth::SentCode::from(code).to_bytes()));
    let phone = AuthInput::Phone("+1 555 0100".into());
    let step = adapter.authenticate(phone).await.unwrap();
    let asks = AuthStep::Code {
        hint: "app".into(),
        resend_after: None,
    };
    assert_eq!(step, asks);
    assert_eq!(server.state().moved_to, Some(4));

    server.answer::<f::auth::SignIn>(Err(rpc_error(400, "PHONE_CODE_INVALID")));
    let wrong = AuthInput::Code("11111".into());
    assert_eq!(adapter.authenticate(wrong).await.unwrap(), asks);
    let request = server.requests::<f::auth::SignIn>().remove(0);
    assert_eq!(request.phone_code_hash, "code hash");

    server.answer::<f::auth::SignIn>(Err(rpc_error(401, "SESSION_PASSWORD_NEEDED")));
    server.answer::<f::account::GetPassword>(Ok(password()));
    let right = AuthInput::Code("22222".into());
    let step = adapter.authenticate(right).await.unwrap();
    let asks = AuthStep::Password {
        hint: "a tree".into(),
        browser: false,
    };
    assert_eq!(step, asks);

    server.answer::<f::account::GetPassword>(Ok(password()));
    server.answer::<f::auth::CheckPassword>(Err(rpc_error(400, "PASSWORD_HASH_INVALID")));
    let wrong = AuthInput::Password("oak".into());
    assert_eq!(adapter.authenticate(wrong).await.unwrap(), asks);
    assert_eq!(super::session::self_id(&store).unwrap(), None);

    server.answer::<f::account::GetPassword>(Ok(password()));
    server.answer::<f::auth::CheckPassword>(Ok(authorization().to_bytes()));
    let right = AuthInput::Password("elm".into());
    assert_eq!(adapter.authenticate(right).await.unwrap(), done());
    assert_eq!(super::session::self_id(&store).unwrap(), Some(ME));
    for request in server.requests::<f::auth::CheckPassword>() {
        let tl::enums::InputCheckPasswordSrp::Srp(answer) = request.password else {
            panic!("no answer to the challenge");
        };
        assert_eq!(
            (answer.srp_id, answer.a.len(), answer.m1.len()),
            (77, 256, 32)
        );
    }
}

#[tokio::test]
async fn a_code_sent_by_email_is_checked_as_one() {
    let server = Server::new("u");
    let account = Account::new();
    let adapter = server.connect(&account.open(), QUEUE);
    let by_email = tl::types::auth::SentCodeTypeEmailCode {
        apple_signin_allowed: false,
        google_signin_allowed: false,
        email_pattern: "a***@example.org".into(),
        length: 6,
        reset_available_period: None,
        reset_pending_date: None,
    };
    let code = tl::types::auth::SentCode {
        r#type: by_email.into(),
        phone_code_hash: "code hash".into(),
        next_type: None,
        timeout: None,
    };
    server.answer::<f::auth::SendCode>(Ok(tl::enums::auth::SentCode::from(code).to_bytes()));
    let phone = AuthInput::Phone("+1 555 0100".into());
    let asks = adapter.authenticate(phone).await.unwrap();
    assert_eq!(
        asks,
        AuthStep::Code {
            hint: "email".into(),
            resend_after: None,
        }
    );
    server.answer::<f::auth::SignIn>(Ok(authorization().to_bytes()));
    let answer = AuthInput::Code("222222".into());
    assert_eq!(adapter.authenticate(answer).await.unwrap(), done());
    let request = server.requests::<f::auth::SignIn>().remove(0);
    assert_eq!(request.phone_code, None);
    let sent = tl::types::EmailVerificationCode {
        code: "222222".into(),
    };
    assert_eq!(request.email_verification, Some(sent.into()));
}

#[tokio::test]
async fn another_code_can_be_asked_for() {
    let server = Server::new("u");
    let account = Account::new();
    let adapter = server.connect(&account.open(), QUEUE);
    assert!(adapter.authenticate(AuthInput::Resend).await.is_err());
    let code = tl::types::auth::SentCode {
        r#type: tl::types::auth::SentCodeTypeApp { length: 5 }.into(),
        phone_code_hash: "first".into(),
        next_type: Some(tl::enums::auth::CodeType::Sms),
        timeout: Some(60),
    };
    server.answer::<f::auth::SendCode>(Ok(tl::enums::auth::SentCode::from(code).to_bytes()));
    let phone = AuthInput::Phone("+1 555 0100".into());
    let asks = |hint: &str, resend_after| AuthStep::Code {
        hint: hint.into(),
        resend_after,
    };
    let step = adapter.authenticate(phone).await.unwrap();
    assert_eq!(step, asks("app", Some(60)));

    // A wrong code doesn't start the wait anew.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    server.answer::<f::auth::SignIn>(Err(rpc_error(400, "PHONE_CODE_INVALID")));
    let wrong = AuthInput::Code("11111".into());
    let step = adapter.authenticate(wrong).await.unwrap();
    let AuthStep::Code {
        resend_after: Some(left),
        ..
    } = step
    else {
        panic!("{step:?}");
    };
    assert!(left < 60, "{left}");

    let code = tl::types::auth::SentCode {
        r#type: tl::types::auth::SentCodeTypeSms { length: 5 }.into(),
        phone_code_hash: "second".into(),
        next_type: None,
        timeout: None,
    };
    server.answer::<f::auth::ResendCode>(Ok(tl::enums::auth::SentCode::from(code).to_bytes()));
    let step = adapter.authenticate(AuthInput::Resend).await.unwrap();
    assert_eq!(step, asks("sms", None));
    let request = server.requests::<f::auth::ResendCode>().remove(0);
    assert_eq!(request.phone_code_hash, "first");

    server.answer::<f::auth::SignIn>(Ok(authorization().to_bytes()));
    let right = AuthInput::Code("22222".into());
    assert_eq!(adapter.authenticate(right).await.unwrap(), done());
    let request = server.requests::<f::auth::SignIn>().pop().unwrap();
    assert_eq!(request.phone_code_hash, "second");
}

/// Taking it for "not signed in" would get the account removed.
#[tokio::test]
async fn a_damaged_login_is_an_error() {
    let account = Account::new();
    let store = account.open();
    let adapter = Server::new("u").connect(&store, QUEUE);
    assert!(!adapter.is_signed_in().unwrap());
    set_self_id(&store, ME).unwrap();
    assert!(adapter.is_signed_in().unwrap());
    let mut write = crate::chat::store::PrivateWrite {
        space: super::session::AUTH.into(),
        key: super::session::SELF.into(),
        value: Some(b"?".to_vec()),
    };
    store.write_private(std::slice::from_ref(&write)).unwrap();
    assert!(adapter.is_signed_in().is_err());
    write.value = None;
    store.write_private(&[write]).unwrap();
    assert!(!adapter.is_signed_in().unwrap());
}

#[tokio::test]
async fn signing_in_with_a_qr_code() {
    use tl::enums::auth::LoginToken;
    use tl::types::auth as t;
    let server = Server::new("u");
    let account = Account::new();
    let store = account.open();
    let adapter = server.connect(&store, QUEUE);
    let token = LoginToken::from(t::LoginToken {
        expires: 30,
        token: vec![255, 254],
    });
    server.answer::<f::auth::ExportLoginToken>(Ok(token.to_bytes()));
    let step = adapter.authenticate(AuthInput::Qr).await.unwrap();
    let shown = AuthStep::Qr {
        payload: "tg://login?token=__4".into(),
        expires_at: 30_000,
    };
    assert_eq!(step, shown);

    let elsewhere = LoginToken::from(t::LoginTokenMigrateTo {
        dc_id: 5,
        token: vec![9],
    });
    let scanned = LoginToken::from(t::LoginTokenSuccess {
        authorization: authorization(),
    });
    server.answer::<f::auth::ExportLoginToken>(Ok(elsewhere.to_bytes()));
    server.answer::<f::auth::ImportLoginToken>(Ok(scanned.to_bytes()));
    let step = adapter.authenticate(AuthInput::Poll).await.unwrap();
    assert_eq!(step, done());
    assert_eq!(server.state().moved_to, Some(5));
}

#[tokio::test]
async fn login_keys_and_the_home_server_survive_a_restart() {
    use grammers_session::Session;
    let account = Account::new();
    {
        let session = StoreSession::load(account.open(), false).unwrap();
        let mut server = session.dc_option(4).unwrap().unwrap();
        assert_eq!(server.auth_key, None);
        server.auth_key = Some([7; 256]);
        session.set_dc_option(&server).await.unwrap();
        session.set_home_dc_id(4).await.unwrap();
    }
    let session = StoreSession::load(account.open(), false).unwrap();
    assert_eq!(session.home_dc_id().unwrap(), 4);
    let server = session.dc_option(4).unwrap().unwrap();
    assert_eq!(server.auth_key, Some([7; 256]));
}

/// Without contacting anybody: connecting waits for the first request.
#[tokio::test]
async fn an_adapter_starts_without_a_connection() {
    let account = Account::new();
    let credentials = ApiCredentials {
        id: 1,
        hash: String::new(),
        test_servers: true,
    };
    let adapter = TelegramAdapter::new(account.open(), credentials).unwrap();
    let step = adapter.authenticate(AuthInput::Start).await.unwrap();
    assert_eq!(step, AuthStep::Phone);
    assert!(adapter.run(None, sink(&account.open())).await.is_err());
}

fn converted(message: tl::types::Message) -> (RemoteMessage, Vec<Change>) {
    let account = Account::new();
    let peers = Peers::load(&account.open()).unwrap();
    let mut converter = Converter::new(ME, &peers);
    converter.message(message.into(), false);
    let mut changes = converter.batch.changes;
    let Change::Message(message) = changes.remove(0) else {
        panic!("no message");
    };
    (message, changes)
}

#[test]
fn formatting_goes_there_and_back() {
    let mut message = message("c100", 7, GRACE, 100, "👋 hello Alan");
    let bold = tl::types::MessageEntityBold {
        offset: 3,
        length: 5,
    };
    let mention = tl::types::MessageEntityMentionName {
        offset: 9,
        length: 4,
        user_id: 6,
    };
    message.entities = Some(vec![bold.clone().into(), mention.into()]);
    let (converted, _) = converted(message);
    let marked: Vec<_> = converted
        .content
        .entities
        .iter()
        .map(|entity| &converted.content.text[entity.start..entity.end])
        .collect();
    assert_eq!(marked, ["hello", "Alan"]);
    assert_eq!(converted.sender.as_deref(), Some("u5"));

    let account = Account::new();
    let peers = Peers::load(&account.open()).unwrap();
    // Nobody can be mentioned without an access hash.
    assert_eq!(entities(&converted.content, &peers), [bold.into()]);
    peers.learn("u6", 6000);
    assert_eq!(entities(&converted.content, &peers).len(), 2);
}

#[test]
fn what_a_message_carries_is_kept() {
    let mut edited = message("u5", 7, GRACE, 100, "hi");
    edited.edit_date = Some(200);
    edited.edit_hide = true;
    edited.ttl_period = Some(60);
    let count = tl::types::ReactionCount {
        chosen_order: Some(0),
        reaction: tl::types::ReactionEmoji {
            emoticon: "👍".into(),
        }
        .into(),
        count: 3,
    };
    edited.reactions = Some(
        tl::types::MessageReactions {
            min: false,
            can_see_list: false,
            reactions_as_tags: false,
            results: vec![count.into()],
            recent_reactions: None,
            top_reactors: None,
        }
        .into(),
    );
    let (message_, changes) = converted(edited);
    // Telegram revises messages on its own, such as for a link preview.
    assert_eq!((message_.revision, message_.edited), (200, false));
    assert_eq!(message_.expires_at, Some(160_000));
    assert_eq!(message_.refs, [RemoteRef::new("", "7")]);
    let Change::ReactionTotals { totals, .. } = &changes[0] else {
        panic!("no reactions");
    };
    assert_eq!((totals[0].count, totals[0].mine), (3, true));

    let mut dice = message("c100", 8, GRACE, 100, "");
    dice.media = Some(
        tl::types::MessageMediaDice {
            value: 3,
            emoticon: "🎲".into(),
            game_outcome: None,
        }
        .into(),
    );
    let (dice, _) = converted(dice);
    assert_eq!(dice.content.unsupported.as_deref(), Some("dice"));
    assert_eq!(dice.content.text, "🎲");
    assert_eq!(dice.refs, [RemoteRef::new("c100", "8")]);
}

/// A channel's messages are one copy: deleting one "for me" would take it from
/// everyone.
#[tokio::test]
async fn deleting_for_one_is_refused_where_it_would_be_for_all() {
    let server = Server::new("u");
    let (_account, store) = synced(&server, "u5").await;
    let adapter = server.connect(&store, QUEUE);
    let prepare = |conversation: &str, for_everyone| {
        let command = Command::Delete {
            conversation: conversation.into(),
            targets: vec![RemoteRef::new("", "1")],
            for_everyone,
        };
        adapter.prepare("00000000000000ff0000000000000000", command)
    };
    assert!(prepare("c7", false).is_err());
    assert!(prepare("c7", true).is_ok());
    assert!(prepare("u5", false).is_ok());
    assert!(prepare("g5", false).is_ok());
}

fn bytes(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i / 7) as u8).collect()
}

/// Telegram has the file and knows who sent it, so neither is sent again, even
/// if its answer to the first try is lost.
#[tokio::test]
async fn a_message_is_forwarded_by_telegram_itself() {
    for lost in [false, true] {
        let server = Server::new("u");
        let account = Account::new();
        let store = account.open();
        server.sign_in(&store);
        server.say("g100", "elsewhere");
        server.state().attach = Some(document(7, 2, "plan.pdf", "application/pdf", 9));
        let there = server.say("u5", "the plan");
        let adapter = server.connect(&store, QUEUE);
        sync(&adapter, &sink(&store)).await;
        let from = store.conversations(false).unwrap();
        let from = from.iter().find(|row| row.remote_id == "u5").unwrap();
        let original = store.timeline(from.id, None, 1).unwrap().remove(0);
        if lost {
            server.fail_next_send(SendFault::LostAnswer);
        }
        let command = Command::Send {
            conversation: "g100".into(),
            content: Content {
                forwarded: Some(Forwarded {
                    author: "u5".into(),
                    of: Some(Original {
                        conversation: "u5".into(),
                        message: there.clone(),
                    }),
                    ..Forwarded::default()
                }),
                ..original.content.clone()
            },
            reply_to: None,
            thread: None,
        };
        let id = store.enqueue(command, now_ms()).unwrap().unwrap();
        let runtime = AccountRuntime::start(store.clone(), server.adapter(&store))
            .await
            .unwrap();
        same_as_service(&store, &server).await;
        let row = store.message(id).unwrap().unwrap();
        assert_eq!(row.state, MessageState::Ok);
        let before = row.content.forwarded.as_ref().unwrap();
        assert_eq!((before.author.as_str(), &before.of), ("u5", &None));
        assert!(row.content.media[0].source.contains("access_hash"));
        assert_eq!(stored(&store)["g100"].len(), 2);
        assert!(server.requests::<f::messages::SendMedia>().is_empty());
        runtime.stop().await.unwrap();
    }
}

#[tokio::test]
async fn what_a_chat_keeps_to_itself_is_not_forwarded() {
    let server = Server::new("u");
    let (_account, store) = synced(&server, "u5").await;
    server.answer::<f::messages::ForwardMessages>(Err(rpc_error(400, "CHAT_FORWARDS_RESTRICTED")));
    let adapter = server.connect(&store, QUEUE);
    let command = Command::Send {
        conversation: "u5".into(),
        content: Content {
            forwarded: Some(Forwarded {
                of: Some(Original {
                    conversation: "u5".into(),
                    message: RemoteRef::new("", "1"),
                }),
                ..Forwarded::default()
            }),
            ..Content::text("first")
        },
        reply_to: None,
        thread: None,
    };
    let prepared = adapter
        .prepare("00000000000000ff0000000000000000", command)
        .unwrap();
    let Outcome::Rejected(why) = adapter.execute(&prepared).await.unwrap() else {
        panic!("not refused");
    };
    assert!(why.contains("forwarded"), "{why}");
}

/// A file is asked for where it is, by an account that server has yet to meet.
#[tokio::test]
async fn a_file_is_fetched_from_wherever_it_is() {
    for room in ["u5", "c100"] {
        let server = Server::new("u");
        let account = Account::new();
        let store = account.open();
        server.sign_in(&store);
        let content = bytes(1_300_000);
        server.state().files.insert(7, content.clone());
        server.state().attach = Some(document(7, 3, "plan.pdf", "application/pdf", content.len()));
        server.say(room, "the plan");
        let adapter = server.connect(&store, QUEUE);
        sync(&adapter, &sink(&store)).await;
        let id = store.conversations(false).unwrap()[0].id;
        let row = store.timeline(id, None, 1).unwrap().remove(0);
        let media = &row.content.media[0];
        assert_eq!(store.file(row.id, media), None);

        let refused = |code, name| Err(rpc_error(code, name));
        server.answer::<f::upload::GetFile>(refused(401, "AUTH_KEY_UNREGISTERED"));
        let exported = tl::types::auth::ExportedAuthorization {
            id: 1,
            bytes: vec![2],
        };
        let exported = tl::enums::auth::ExportedAuthorization::from(exported);
        server.answer::<f::auth::ExportAuthorization>(Ok(exported.to_bytes()));
        server.answer::<f::auth::ImportAuthorization>(Ok(authorization().to_bytes()));
        server.answer::<f::upload::GetFile>(refused(400, "FILE_REFERENCE_EXPIRED"));
        server.answer::<f::upload::GetFile>(refused(303, "FILE_MIGRATE_4"));
        let to = store.new_download().unwrap();
        adapter
            .download(room, &row.refs[0], media, &to)
            .await
            .unwrap();
        store.keep_download(row.id, media, &to).unwrap();
        let kept = store.file(row.id, media).unwrap();
        assert_eq!(std::fs::read(&kept).unwrap(), content);
        assert_eq!(kept.extension().unwrap(), "pdf");
        // Refused, introduced, out of date, elsewhere, and then three pieces.
        assert_eq!(server.state().asked, [3, 3, 3, 3, 4, 4, 4]);
        assert!(server.state().answers.is_empty());
    }
}

/// Telegram takes only the last authorization it gave out.
#[tokio::test]
async fn files_fetched_at_once_introduce_the_account_once() {
    let server = Server::new("u");
    let account = Account::new();
    let store = account.open();
    server.sign_in(&store);
    let content = bytes(1000);
    for id in [7, 8] {
        server.state().files.insert(id, content.clone());
        server.state().attach = Some(document(id, 3, "a.tgs", "application/x-tgsticker", 1000));
        server.say("u5", "");
    }
    let adapter = server.connect(&store, QUEUE);
    sync(&adapter, &sink(&store)).await;
    let id = store.conversations(false).unwrap()[0].id;
    let rows = store.timeline(id, None, 2).unwrap();
    server.state().strangers.insert(3);
    server.answer::<f::auth::ImportAuthorization>(Ok(authorization().to_bytes()));
    let fetch = async |row: &crate::chat::store::MessageRow| {
        let to = store.new_download().unwrap();
        let media = &row.content.media[0];
        adapter.download("u5", &row.refs[0], media, &to).await?;
        anyhow::Ok(std::fs::read(&to)?)
    };
    let (one, other) = tokio::join!(fetch(&rows[0]), fetch(&rows[1]));
    assert_eq!((one.unwrap(), other.unwrap()), (content.clone(), content));
    assert_eq!(server.requests::<f::auth::ExportAuthorization>().len(), 1);
}

#[tokio::test]
async fn a_file_is_sent_and_stays_here() {
    let photo = ("tree.png", "image/png");
    let movie = ("tree.mp4", "video/mp4");
    for (room, (name, mime), size, fault, refused) in [
        ("u5", photo, 700_000, None, false),
        ("u5", photo, 700_000, None, true),
        ("c100", movie, 11 * 1024 * 1024, None, false),
        ("g100", movie, 5, Some(SendFault::LostAnswer), false),
        ("c100", movie, 5, Some(SendFault::LostSend), false),
    ] {
        let server = Server::new("u");
        let (account, store) = synced(&server, room).await;
        if let Some(fault) = fault {
            server.fail_next_send(fault);
        }
        if refused {
            let refusal = Err(rpc_error(400, "PHOTO_INVALID_DIMENSIONS"));
            server.answer::<f::messages::SendMedia>(refusal);
        }
        let picked = account.dir.join(name);
        std::fs::write(&picked, bytes(size)).unwrap();
        let media = store.import_file(&picked, name, mime).unwrap();
        std::fs::remove_file(&picked).unwrap();
        let content = Content {
            media: vec![media],
            ..Content::text("a tree")
        };
        let command = Command::Send {
            conversation: room.into(),
            content,
            reply_to: None,
            thread: None,
        };
        let id = store.enqueue(command, now_ms()).unwrap().unwrap();
        let row = store.message(id).unwrap().unwrap();
        assert!(store.file(id, &row.content.media[0]).is_some());

        let runtime = AccountRuntime::start(store.clone(), server.adapter(&store))
            .await
            .unwrap();
        same_as_service(&store, &server).await;
        let row = store.message(id).unwrap().unwrap();
        let media = &row.content.media[0];
        assert!(media.source.contains("access_hash"), "{}", media.source);
        let kept = store.file(id, media).unwrap();
        assert_eq!(std::fs::read(&kept).unwrap(), bytes(size));
        let there: Vec<_> = server.state().files.values().cloned().collect();
        assert!(there.contains(&bytes(size)));
        let as_photo = server
            .requests::<f::messages::SendMedia>()
            .iter()
            .map(|r| matches!(r.media, tl::enums::InputMedia::UploadedPhoto(_)))
            .collect::<Vec<_>>();
        match (mime, refused) {
            ("image/png", true) => assert_eq!(as_photo, [true, false]),
            ("image/png", false) => assert_eq!(as_photo, [true]),
            _ => assert!(!as_photo.contains(&true)),
        }
        // Nothing but that is left over.
        let files = std::fs::read_dir(kept.parent().unwrap()).unwrap();
        assert_eq!(files.count(), 1);
        runtime.stop().await.unwrap();
    }
}

#[tokio::test]
async fn a_voice_message_is_sent_as_one() {
    let server = Server::new("u");
    let (account, store) = synced(&server, "u5").await;
    let picked = account.dir.join("note.m4a");
    std::fs::write(&picked, bytes(5)).unwrap();
    let media = store.import_file(&picked, "note.m4a", "audio/mp4").unwrap();
    let command = Command::Send {
        conversation: "u5".into(),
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
    };
    let id = store.enqueue(command, now_ms()).unwrap().unwrap();
    let runtime = AccountRuntime::start(store.clone(), server.adapter(&store))
        .await
        .unwrap();
    same_as_service(&store, &server).await;
    let row = store.message(id).unwrap().unwrap();
    let media = &row.content.media[0];
    assert!(media.source.contains("access_hash"), "{}", media.source);
    assert_eq!((media.kind, media.duration_ms), (MediaKind::Voice, 2000));
    assert!(store.file(id, media).is_some());
    runtime.stop().await.unwrap();
}

#[tokio::test]
async fn where_a_photo_was_taken_stays_here() {
    let server = Server::new("u");
    let (account, store) = synced(&server, "u5").await;
    let photo = b"\xff\xd8\xff\xfe\0\x06home\xff\xd9";
    let send = |name: &str, bytes: &[u8]| {
        let picked = account.dir.join(name);
        std::fs::write(&picked, bytes).unwrap();
        // As a file, which Telegram passes on as it is.
        let media = store.import_file(&picked, name, "application/octet-stream");
        let command = Command::Send {
            conversation: "u5".into(),
            content: Content {
                media: vec![media.unwrap()],
                ..Content::default()
            },
            reply_to: None,
            thread: None,
        };
        store.enqueue(command, now_ms()).unwrap().unwrap()
    };
    let sent = send("tree.jpg", photo);
    let damaged = send("half.jpg", &photo[..8]);
    let runtime = AccountRuntime::start(store.clone(), server.adapter(&store))
        .await
        .unwrap();
    eventually("both are dealt with", || {
        let state = |id| store.message(id).unwrap().unwrap().state;
        state(sent) == MessageState::Ok && state(damaged) == MessageState::Failed
    })
    .await;
    let there: Vec<_> = server.state().files.values().cloned().collect();
    assert_eq!(there, [b"\xff\xd8\xff\xef\0\x06\0\0\0\0\xff\xd9".to_vec()]);
    let row = store.message(sent).unwrap().unwrap();
    let kept = store.file(sent, &row.content.media[0]).unwrap();
    assert_eq!(std::fs::read(kept).unwrap(), photo);
    runtime.stop().await.unwrap();
}

/// Two files without words are told apart by their size, or not at all.
#[tokio::test]
async fn a_file_from_another_device_is_not_taken_for_ours() {
    for (other, known) in [(9, true), (5, false)] {
        let server = Server::new("u");
        let (account, store) = synced(&server, "u5").await;
        let picked = account.dir.join("tree.bin");
        std::fs::write(&picked, bytes(5)).unwrap();
        let media = store.import_file(&picked, "tree.bin", "application/octet-stream");
        let command = Command::Send {
            conversation: "u5".into(),
            content: Content {
                media: vec![media.unwrap()],
                ..Content::default()
            },
            reply_to: None,
            thread: None,
        };
        let adapter = server.connect(&store, QUEUE);
        let prepared = adapter.prepare("00000000000000ff0000000000000000", command);
        let prepared = prepared.unwrap();
        server.state().attach = Some(document(7, 2, "x", "application/octet-stream", other));
        server.say_as_me("u5", "");
        server.fail_next_send(SendFault::LostAnswer);
        adapter.execute(&prepared).await.unwrap_err();
        match adapter.execute(&prepared).await.unwrap() {
            Outcome::Confirmed(receipt) if known => assert_eq!(receipt.position, Some(3)),
            // Trying on and on would hold up what follows.
            Outcome::Rejected(_) if !known => {}
            outcome => panic!("{outcome:?}"),
        }
    }
}

#[tokio::test]
async fn a_photo_that_destroys_itself_is_not_kept() {
    let server = Server::new("u");
    let (_account, store) = synced(&server, "u5").await;
    let mut media = document(7, 2, "x.mp4", "video/mp4", 5);
    if let tl::enums::MessageMedia::Document(media) = &mut media {
        media.ttl_seconds = Some(10);
    }
    server.state().attach = Some(media);
    server.say("u5", "");
    sync(&server.connect(&store, QUEUE), &sink(&store)).await;
    let id = store.conversations(false).unwrap()[0].id;
    let row = store.timeline(id, None, 1).unwrap().remove(0);
    assert_eq!(row.content.unsupported.as_deref(), Some("view_once"));
    assert!(row.content.media.is_empty());
}

/// It may be on another server than the account.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_accounts_own_picture_is_fetched_once() {
    let account = Account::new();
    let server = Server::new("u");
    let store = account.open();
    server.sign_in(&store);
    let adapter = server.connect(&store, QUEUE);
    let me = |photo: Option<i64>| {
        let mut me = user(ME, "Ada");
        me.photo = photo.map(|photo_id| {
            tl::types::UserProfilePhoto {
                has_video: false,
                personal: false,
                photo_id,
                stripped_thumb: None,
                dc_id: 3,
            }
            .into()
        });
        Ok(vec![tl::enums::User::from(me)].to_bytes())
    };
    let exported = tl::types::auth::ExportedAuthorization {
        id: 1,
        bytes: vec![2],
    };
    let exported = tl::enums::auth::ExportedAuthorization::from(exported);
    let file = tl::enums::upload::File::from(tl::types::upload::File {
        r#type: tl::enums::storage::FileType::FileJpeg,
        mtime: 0,
        bytes: b"a face".to_vec(),
    });
    server.answer::<f::users::GetUsers>(me(Some(8)));
    server.answer::<f::upload::GetFile>(Err(rpc_error(401, "AUTH_KEY_UNREGISTERED")));
    server.answer::<f::auth::ExportAuthorization>(Ok(exported.to_bytes()));
    server.answer::<f::auth::ImportAuthorization>(Ok(authorization().to_bytes()));
    server.answer::<f::upload::GetFile>(Ok(file.to_bytes()));
    let new = Picture::New {
        id: "8".into(),
        image: b"a face".to_vec(),
    };
    assert_eq!(adapter.picture("7").await.unwrap(), new);
    assert_eq!(server.state().asked, [3, 3, 3]);
    server.answer::<f::users::GetUsers>(me(Some(8)));
    assert_eq!(adapter.picture("8").await.unwrap(), Picture::Same);
    server.answer::<f::users::GetUsers>(me(None));
    assert_eq!(adapter.picture("8").await.unwrap(), Picture::Without);
    assert!(server.state().answers.is_empty());
}

fn row(store: &ChatStore, conversation: &str) -> Option<crate::chat::store::ConversationRow> {
    let mut all = store.conversations(false).unwrap();
    all.extend(store.conversations(true).unwrap());
    all.into_iter().find(|row| row.remote_id == conversation)
}

#[tokio::test]
async fn chats_are_muted_pinned_archived_and_left() {
    let server = Server::new("u");
    let (_account, store) = synced(&server, "c100").await;
    let sink = sink(&store);
    let adapter = server.connect(&store, QUEUE);
    let conversation = || "c100".to_string();
    let yes = || Ok(true.to_bytes());

    let settings = tl::types::PeerNotifySettings {
        show_previews: Some(false),
        silent: None,
        mute_until: None,
        ios_sound: None,
        android_sound: None,
        other_sound: Some(tl::enums::NotificationSound::None),
        stories_muted: None,
        stories_hide_sender: None,
        stories_ios_sound: None,
        stories_android_sound: None,
        stories_other_sound: None,
    };
    let settings = tl::enums::PeerNotifySettings::from(settings);
    server.answer::<f::account::GetNotifySettings>(Ok(settings.to_bytes()));
    server.answer::<f::account::UpdateNotifySettings>(yes());
    let mute = Action::Mute {
        conversation: conversation(),
        muted: true,
    };
    adapter.act(mute, sink.clone()).await.unwrap();
    assert_eq!(row(&store, "c100").unwrap().muted_until, i64::MAX);
    let asked = server.requests::<f::account::UpdateNotifySettings>();
    let tl::enums::InputPeerNotifySettings::Settings(new) = &asked[0].settings;
    // The rest stays as it was.
    assert_eq!(new.mute_until, Some(i32::MAX));
    assert_eq!(new.show_previews, Some(false));
    assert_eq!(new.sound, Some(tl::enums::NotificationSound::None));

    server.answer::<f::messages::ToggleDialogPin>(yes());
    let pin = || Action::Pin {
        conversation: conversation(),
        pinned: true,
    };
    adapter.act(pin(), sink.clone()).await.unwrap();
    assert!(row(&store, "c100").unwrap().pinned);
    let full = Err(rpc_error(400, "PINNED_DIALOGS_TOO_MUCH"));
    server.answer::<f::messages::ToggleDialogPin>(full);
    let full = adapter.act(pin(), sink.clone()).await.unwrap_err();
    assert!(full.to_string().contains("as many"), "{full}");

    let updates = || Ok(tl::enums::Updates::TooLong.to_bytes());
    server.answer::<f::folders::EditPeerFolders>(updates());
    let archive = Action::Archive {
        conversation: conversation(),
        archived: true,
    };
    adapter.act(archive, sink.clone()).await.unwrap();
    let chat = row(&store, "c100").unwrap();
    assert!(chat.archived && !chat.pinned);

    server.answer::<f::channels::LeaveChannel>(updates());
    let leave = Action::Leave {
        conversation: conversation(),
    };
    adapter.act(leave, sink.clone()).await.unwrap();
    assert!(row(&store, "c100").is_none());
    // What was on its way still has it.
    let mut converter = super::convert::Converter::new(1, &adapter.peers);
    converter.chats(vec![channel(100, "Late").into()]);
    sink.commit(converter.batch).await.unwrap();
    assert!(row(&store, "c100").is_none());
    let direct = Action::Leave {
        conversation: "u5".into(),
    };
    assert!(adapter.act(direct, sink).await.is_err());
}

#[tokio::test]
async fn chats_begin_with_an_address() {
    let server = Server::new("u");
    let (_account, store) = synced(&server, "u5").await;
    let sink = sink(&store);
    let adapter = server.connect(&store, QUEUE);
    let join = async |address: &str| {
        let address = address.to_string();
        adapter.act(Action::Join { address }, sink.clone()).await
    };
    let resolved = |peer: tl::enums::Peer, chats, users| {
        let found = tl::types::contacts::ResolvedPeer { peer, chats, users };
        Ok(tl::enums::contacts::ResolvedPeer::from(found).to_bytes())
    };

    let mut grace = user(8, "Grace");
    grace.access_hash = Some(8000);
    let found = resolved(peer("u8"), vec![], vec![grace.into()]);
    server.answer::<f::contacts::ResolveUsername>(found);
    assert_eq!(join("@grace_h").await.unwrap().as_deref(), Some("u8"));
    let chat = row(&store, "u8").unwrap();
    assert!(chat.capabilities.send && chat.title == "Grace");
    // There may be messages from before.
    assert_eq!(store.gaps(chat.id).unwrap(), [(i64::MIN, i64::MAX)]);

    let club = |left| {
        let mut club = channel(300, "Book club");
        club.left = left;
        club.access_hash = Some(300_000);
        tl::enums::Chat::from(club)
    };
    let found = resolved(peer("c300"), vec![club(true)], vec![]);
    server.answer::<f::contacts::ResolveUsername>(found);
    let updates = tl::types::Updates {
        updates: vec![],
        users: vec![],
        chats: vec![club(false)],
        date: 0,
        seq: 0,
    };
    let joined = tl::types::messages::ChatInviteJoinResultOk {
        updates: updates.into(),
    };
    let joined = tl::enums::messages::ChatInviteJoinResult::Ok(joined).to_bytes();
    server.answer::<f::channels::JoinChannel>(Ok(joined));
    let key = join("https://t.me/book_club").await.unwrap();
    assert_eq!(key.as_deref(), Some("c300"));
    assert!(row(&store, "c300").unwrap().joined);

    let nobody = Err(rpc_error(400, "USERNAME_NOT_OCCUPIED"));
    server.answer::<f::contacts::ResolveUsername>(nobody);
    let nobody = join("@nobody").await.unwrap_err();
    assert!(nobody.to_string().contains("Nobody"), "{nobody}");
}

#[tokio::test]
async fn those_in_a_group_can_be_mentioned() {
    let server = Server::new("u");
    let (_account, store) = synced(&server, "c100").await;
    let adapter = server.connect(&store, QUEUE);
    let mut ada = user(71, "Ada");
    ada.last_name = Some("L".into());
    let mut bob = user(72, "Bob");
    bob.username = Some("bob_b".into());
    let mut gone = user(73, "");
    gone.deleted = true;
    // Let the others in, and left.
    let inviter = user(74, "Eve");
    let users = || {
        [&ada, &bob, &gone, &inviter]
            .map(|user| user.clone().into())
            .to_vec()
    };
    let there = || {
        let one = |user_id| tl::types::ChannelParticipant {
            user_id,
            date: 0,
            subscription_until_date: None,
            rank: None,
        };
        [71, 72, 73].map(|id| one(id).into()).to_vec()
    };
    let found = tl::types::channels::ChannelParticipants {
        count: 3,
        participants: there(),
        chats: Vec::new(),
        users: users(),
    };
    let found = tl::enums::channels::ChannelParticipants::from(found);
    server.answer::<f::channels::GetParticipants>(Ok(found.to_bytes()));
    let answer = adapter.members("c100", "b", false, sink(&store));
    let answer = answer.await.unwrap();
    let member = |id: &str, name: &str, handle: &str| Member {
        id: id.into(),
        name: name.into(),
        handle: handle.into(),
        handle_is_enough: !handle.is_empty(),
    };
    let both = vec![member("u71", "Ada L", ""), member("u72", "Bob", "bob_b")];
    assert_eq!(answer, (both, false));
    let asked = server.requests::<f::channels::GetParticipants>();
    let tl::enums::ChannelParticipantsFilter::ChannelParticipantsMentions(filter) =
        &asked[0].filter
    else {
        panic!("another filter");
    };
    assert_eq!(filter.q.as_deref(), Some("b"));

    // The whole list, and a chat with one of them.
    let few = tl::types::channels::ChannelParticipants {
        count: 2,
        participants: there(),
        chats: Vec::new(),
        users: users(),
    };
    let few = tl::enums::channels::ChannelParticipants::from(few);
    server.answer::<f::channels::GetParticipants>(Ok(few.to_bytes()));
    let all = adapter.members("c100", "", true, sink(&store)).await;
    let (all, complete) = all.unwrap();
    assert_eq!((all.len(), complete), (2, true));
    let asked = server.requests::<f::channels::GetParticipants>();
    let filter = &asked[1].filter;
    assert!(matches!(
        filter,
        tl::enums::ChannelParticipantsFilter::ChannelParticipantsRecent
    ));
    let write = |actor: &str| {
        adapter.act(
            Action::WriteTo {
                actor: actor.into(),
            },
            sink(&store),
        )
    };
    assert_eq!(write("u71").await.unwrap().as_deref(), Some("u71"));
    assert_eq!(row(&store, "u71").unwrap().kind, ConversationKind::Direct);
    // Somebody Telegram gave no way to write to.
    assert!(write("u99").await.is_err());
    let resolved = |peer: tl::enums::Peer, chats, users| {
        let found = tl::types::contacts::ResolvedPeer { peer, chats, users };
        Ok(tl::enums::contacts::ResolvedPeer::from(found).to_bytes())
    };
    // A name may be a group's, which nobody asked to join.
    let club = channel(300, "Book club").into();
    let found = resolved(peer("c300"), vec![club], vec![]);
    server.answer::<f::contacts::ResolveUsername>(found);
    let err = write("@book_club").await.unwrap_err();
    assert!(err.to_string().contains("not a person"), "{err}");
    let found = resolved(peer("u72"), vec![], vec![bob.clone().into()]);
    server.answer::<f::contacts::ResolveUsername>(found);
    assert_eq!(write("@bob_b").await.unwrap().as_deref(), Some("u72"));

    // One's own name, as somebody else may write it.
    let me = adapter.self_id().unwrap();
    let found = resolved(peer(&format!("u{me}")), vec![], vec![user(me, "Me").into()]);
    server.answer::<f::contacts::ResolveUsername>(found);
    let err = write("@me").await.unwrap_err();
    assert_eq!(err.to_string(), "That is you.");

    // They can be named in a message now.
    let content = Content {
        entities: vec![Entity {
            start: 3,
            end: 9,
            kind: EntityKind::Mention {
                actor: "u71".into(),
            },
        }],
        ..Content::text("hi @Ada L")
    };
    let sent = super::convert::entities(&content, &adapter.peers);
    let [tl::enums::MessageEntity::InputMessageEntityMentionName(mention)] = &*sent else {
        panic!("{sent:?}");
    };
    let tl::enums::InputUser::User(to) = &mention.user_id else {
        panic!("{mention:?}");
    };
    assert_eq!((to.user_id, to.access_hash), (71, 71_000));
}

#[tokio::test]
async fn others_see_that_one_is_writing() {
    let server = Server::new("u");
    let (_account, store) = synced(&server, "c100").await;
    let adapter = server.connect(&store, QUEUE);
    let is_typing = |action: &tl::enums::SendMessageAction| {
        matches!(
            action,
            tl::enums::SendMessageAction::SendMessageTypingAction
        )
    };
    for active in [true, false] {
        server.answer::<f::messages::SetTyping>(Ok(true.to_bytes()));
        adapter.typing("c100", active).await.unwrap();
        let asked = server.requests::<f::messages::SetTyping>();
        assert_eq!(is_typing(&asked.last().unwrap().action), active);
    }
    let refused = Err(rpc_error(400, "CHAT_WRITE_FORBIDDEN"));
    server.answer::<f::messages::SetTyping>(refused);
    assert!(adapter.typing("c100", true).await.is_err());
}

fn picture(photo_id: i64) -> tl::enums::UserProfilePhoto {
    tl::types::UserProfilePhoto {
        has_video: false,
        personal: false,
        photo_id,
        stripped_thumb: None,
        dc_id: 2,
    }
    .into()
}

fn image(bytes: &[u8]) -> Result<Vec<u8>, grammers_mtsender::InvocationError> {
    let file = tl::enums::upload::File::from(tl::types::upload::File {
        r#type: tl::enums::storage::FileType::FileJpeg,
        mtime: 0,
        bytes: bytes.to_vec(),
    });
    Ok(file.to_bytes())
}

#[test]
fn pictures_come_with_people_and_chats() {
    let account = Account::new();
    let peers = Peers::load(&account.open()).unwrap();
    let mut converter = Converter::new(ME, &peers);
    let mut grace = user(GRACE, "Grace");
    grace.photo = Some(picture(8));
    // As another account sees them.
    let mut hidden = user(6, "Alan");
    hidden.min = true;
    hidden.photo = Some(picture(9));
    let mut garden = channel(100, "Garden");
    garden.photo = tl::types::ChatPhoto {
        has_video: false,
        photo_id: 10,
        stripped_thumb: None,
        dc_id: 4,
    }
    .into();
    converter.users(vec![grace.into(), hidden.into()]);
    converter.chats(vec![garden.into(), group(100, "Harbor").into()]);
    let pictures: Vec<_> = converter
        .batch
        .changes
        .into_iter()
        .filter_map(|change| match change {
            Change::Picture { of, source } => Some((of, source.unwrap())),
            _ => None,
        })
        .collect();
    let expected = [("u5", "8.2"), ("c100", "10.4"), ("g100", "")];
    let expected = expected.map(|(of, source)| (of.to_string(), source.to_string()));
    assert_eq!(pictures, expected);

    // That somebody changed something is all this says.
    let mut converter = Converter::new(ME, &peers);
    converter.update(tl::types::UpdateUser { user_id: GRACE }.into());
    let asks = Change::Picture {
        of: "u5".into(),
        source: None,
    };
    assert_eq!(converter.batch.changes, [asks]);
}

#[tokio::test]
async fn a_picture_is_fetched_from_whoever_has_it() {
    let server = Server::new("u");
    let (_account, store) = synced(&server, "u5").await;
    let adapter = server.connect(&store, QUEUE);
    let new = |id: &str, image: &[u8]| Picture::New {
        id: id.into(),
        image: image.to_vec(),
    };
    server.answer::<f::upload::GetFile>(image(b"a face"));
    let found = adapter.picture_of("u5", Some("8.2"), "").await.unwrap();
    assert_eq!(found, new("8.2", b"a face"));

    // Another one by now, which Telegram has to be asked for.
    let mut grace = user(GRACE, "Grace");
    grace.photo = Some(picture(11));
    let grace = vec![tl::enums::User::from(grace)].to_bytes();
    server.answer::<f::upload::GetFile>(Err(rpc_error(400, "LOCATION_INVALID")));
    server.answer::<f::users::GetUsers>(Ok(grace.clone()));
    server.answer::<f::upload::GetFile>(image(b"another"));
    let found = adapter.picture_of("u5", Some("8.2"), "").await.unwrap();
    assert_eq!(found, new("11.2", b"another"));
    server.answer::<f::users::GetUsers>(Ok(grace));
    let found = adapter.picture_of("u5", None, "11.2").await.unwrap();
    assert_eq!(found, Picture::Same);

    let chats = tl::types::messages::Chats {
        chats: vec![group(7, "Harbor").into()],
    };
    let chats = tl::enums::messages::Chats::from(chats);
    server.answer::<f::messages::GetChats>(Ok(chats.to_bytes()));
    let found = adapter.picture_of("g7", None, "3.2").await.unwrap();
    assert_eq!(found, Picture::Without);
    assert!(server.state().answers.is_empty());

    // Asking again wouldn't help.
    server.answer::<f::messages::GetChats>(Err(rpc_error(406, "CHANNEL_PRIVATE")));
    let found = adapter.picture_of("g7", None, "3.2").await.unwrap();
    assert_eq!(found, Picture::Same);
    server.answer::<f::messages::GetChats>(Err(rpc_error(401, "SESSION_REVOKED")));
    adapter.picture_of("g7", None, "3.2").await.unwrap_err();

    // Nobody says how to ask for them.
    adapter.picture_of("u77", None, "").await.unwrap_err();
}

fn photo(id: i64) -> tl::types::Photo {
    let size = tl::types::PhotoSize {
        r#type: "x".into(),
        w: 40,
        h: 20,
        size: 8,
    };
    tl::types::Photo {
        has_stickers: false,
        id,
        access_hash: 1,
        file_reference: vec![1],
        date: 1,
        sizes: vec![size.into()],
        video_sizes: None,
        dc_id: 2,
    }
}

fn link_to(webpage: tl::enums::WebPage) -> tl::enums::MessageMedia {
    tl::types::MessageMediaWebPage {
        force_large_media: false,
        force_small_media: false,
        manual: false,
        safe: false,
        webpage,
    }
    .into()
}

fn page(url: &str) -> tl::enums::WebPage {
    let parts = [
        0u32.to_bytes(),
        9i64.to_bytes(),
        url.to_string().to_bytes(),
        url.to_string().to_bytes(),
        0i32.to_bytes(),
    ];
    let mut page = tl::types::WebPage::from_bytes(&parts.concat()).unwrap();
    page.site_name = Some("Example".into());
    page.title = Some("Garden".into());
    page.photo = Some(photo(12).into());
    page.into()
}

/// Telegram reads pages by itself, which can take longer than the message.
#[tokio::test]
async fn links_say_where_they_lead() {
    let server = Server::new("u");
    let account = Account::new();
    let store = account.open();
    server.sign_in(&store);
    let url = "https://example.org/garden";
    server.state().attach = Some(link_to(page(url)));
    server.say("u5", url);
    let pending = tl::types::WebPagePending {
        id: 9,
        url: None,
        date: 1,
    };
    server.state().attach = Some(link_to(pending.into()));
    server.say("u5", url);
    server.say("u5", "https://example.org/nothing");
    let adapter = server.connect(&store, QUEUE);
    sync(&adapter, &sink(&store)).await;
    let id = store.conversations(false).unwrap()[0].id;
    let mut rows = store.timeline(id, None, 10).unwrap();
    rows.reverse();
    let [ready, pending, none] = &rows[..] else {
        panic!("three messages");
    };
    let preview = ready.content.preview.clone().unwrap();
    assert_eq!((&*preview.title, &*preview.site), ("Garden", "Example"));
    assert!(pending.content.preview.as_ref().unwrap().pending);
    assert!(!none.content.preview.as_ref().unwrap().says_any());

    // One that is covered stays so.
    let mut covered = message("u5", 9, GRACE, 100, url);
    let spoiler = tl::types::MessageEntitySpoiler {
        offset: 0,
        length: url.len() as i32,
    };
    covered.entities = Some(vec![spoiler.into()]);
    covered.media = Some(link_to(page(url)));
    let covered = converted(covered).0.content.preview.unwrap();
    assert!(!covered.says_any());

    let find = |target| adapter.preview("u5", target, url);
    assert_eq!(find(&ready.refs[0]).await.unwrap(), Some(preview.clone()));
    // To be asked again.
    find(&pending.refs[0]).await.unwrap_err();
    // This won't change by asking.
    server.answer::<f::messages::GetMessages>(Err(rpc_error(400, "CHANNEL_PRIVATE")));
    assert_eq!(find(&ready.refs[0]).await.unwrap(), None);

    server.answer::<f::upload::GetFile>(image(b"a garden"));
    let to = store.new_download().unwrap();
    let picture = preview.picture.unwrap();
    adapter
        .download("u5", &ready.refs[0], &Media { size: 8, ..picture }, &to)
        .await
        .unwrap();
    assert_eq!(std::fs::read(&to).unwrap(), b"a garden");
}
