use serde_json::{Value, json};
use std::sync::atomic::Ordering;

use super::*;
use crate::chat::conformance::{KEY, eventually};
use crate::chat::fake::{FakeAdapter, FakeServer};
use crate::chat::model::*;
use crate::chat::store::PrivateWrite;
use crate::chat::{Capabilities, Change, ConversationPatch};
use crate::commands::chat::run;
use crate::test_support::TempDir;

struct Fake {
    server: Arc<FakeServer>,
}

impl Services for Fake {
    fn names(&self) -> Vec<&'static str> {
        vec!["fake"]
    }

    fn adapter(
        &self,
        service: &str,
        store: &Arc<ChatStore>,
    ) -> Result<(Arc<dyn ChatAdapter>, bool)> {
        if service != "fake" {
            bail!("no {service} here");
        }
        let adapter = FakeAdapter {
            server: self.server.clone(),
        };
        Ok((Arc::new(adapter), store.meta(NAME)?.is_some()))
    }
}

struct Fixture {
    chats: Arc<Chats>,
    server: Arc<FakeServer>,
    news: Arc<Mutex<Vec<News>>>,
    dir: TempDir,
}

async fn start(dir: TempDir, server: Arc<FakeServer>) -> Fixture {
    let news = Arc::new(Mutex::new(Vec::new()));
    let heard = news.clone();
    let chats = Chats::start(
        Accounts::open(dir.join("chat"), KEY.into()).unwrap(),
        Box::new(Fake {
            server: server.clone(),
        }),
        Arc::new(move |event| heard.lock().unwrap().push(event)),
    )
    .await
    .unwrap();
    Fixture {
        chats,
        server,
        news,
        dir,
    }
}

impl Fixture {
    async fn new() -> Self {
        start(TempDir::new("chats"), FakeServer::new()).await
    }

    async fn run(&self, command: &str, params: Value) -> Result<Value> {
        run(&self.chats, command, &params).await
    }

    async fn ask(&self, command: &str, params: Value) -> Value {
        self.run(command, params).await.unwrap()
    }

    async fn sign_in(&self) -> String {
        let step = self
            .ask(
                "chat.signIn",
                json!({ "input": "start", "service": "fake" }),
            )
            .await;
        assert_eq!(step["kind"], "password");
        assert_eq!(step["detail"], "it's secret");
        let answer =
            |value| json!({ "input": "password", "attempt": step["attempt"], "value": value });
        let again = self.ask("chat.signIn", answer("wrong")).await;
        assert_eq!(again["kind"], "password");
        let done = self.ask("chat.signIn", answer("secret")).await;
        assert_eq!(done["kind"], "done");
        done["attempt"].as_str().unwrap().into()
    }

    /// The account's only chat, once `check` holds for it.
    async fn chat(&self, check: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..500 {
            let list = self.ask("chat.list", json!({})).await;
            if let Some(chat) = list["chats"].as_array().unwrap().first()
                && check(chat)
            {
                return chat.clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the chat never got there");
    }

    async fn messages(&self, chat: &Value) -> Vec<Value> {
        let page = self
            .ask(
                "chat.messages",
                json!({ "account_id": chat["account_id"], "chat_id": chat["id"] }),
            )
            .await;
        page["messages"].as_array().unwrap().clone()
    }
}

fn text(message: &Value) -> &str {
    message["runs"][0]["text"].as_str().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_account_is_added_used_and_removed() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    let accounts = f.ask("chat.accounts", json!({})).await;
    assert_eq!(accounts["services"], json!(["fake"]));
    assert_eq!(accounts["accounts"][0]["name"], "Ada");
    assert_eq!(accounts["accounts"][0]["problem"], "");

    f.server.push(Change::Conversation(ConversationPatch {
        title: Some("Room".into()),
        capabilities: Some(Capabilities {
            send: true,
            ..Capabilities::default()
        }),
        ..ConversationPatch::new("room")
    }));
    f.server.say("room", "hello");
    let chat = f.chat(|chat| chat["unread"] == 1).await;
    assert_eq!(chat["title"], "Room");
    assert_eq!(chat["can_send"], true);
    assert_eq!(chat["last_message"]["text"], "hello");
    let accounts = f.ask("chat.accounts", json!({})).await;
    assert_eq!(accounts["accounts"][0]["unread"], 1);
    eventually("the window hears of it", || {
        f.news.lock().unwrap().contains(&News::Changed {
            account: account.clone(),
            chats: vec![chat["id"].as_i64().unwrap()],
        })
    })
    .await;

    let hello = f.messages(&chat).await.remove(0);
    f.ask(
        "chat.send",
        json!({ "account_id": account, "chat_id": chat["id"], "text": "hi", "reply_to": hello["id"] }),
    )
    .await;
    f.ask(
        "chat.markRead",
        json!({ "account_id": account, "message_id": hello["id"] }),
    )
    .await;
    f.chat(|chat| chat["unread"] == 0 && chat["last_message"]["state"] == "ok")
        .await;
    let messages = f.messages(&chat).await;
    assert_eq!(
        messages.iter().map(text).collect::<Vec<_>>(),
        ["hi", "hello"]
    );
    assert_eq!(messages[0]["reply_to"]["message_id"], hello["id"]);
    assert_eq!(messages[0]["reply_to"]["text"], "hello");

    for of in ["", &account] {
        let query = json!({ "query": "hello", "account_id": of });
        let found = f.ask("chat.search", query).await;
        assert_eq!(found["hits"][0]["message_id"], hello["id"]);
    }

    // The fake can't be told, as when offline.
    assert!(f.chats.sign_out("nobody", true).await.is_err());
    f.ask(
        "chat.signOut",
        json!({ "account_id": account, "anyway": true }),
    )
    .await;
    assert!(f.chats.accounts().await.unwrap().is_empty());
    assert!(!f.dir.join("chat").join(&account).exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accounts_come_back_and_unfinished_ones_do_not() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    let begin = json!({ "input": "start", "service": "fake" });
    let given_up = f.ask("chat.signIn", begin.clone()).await["attempt"].clone();
    f.ask(
        "chat.signIn",
        json!({ "input": "cancel", "attempt": given_up }),
    )
    .await;
    let cut_short = f.ask("chat.signIn", begin).await["attempt"].clone();
    let there = |dir: &TempDir, id: &Value| dir.join("chat").join(id.as_str().unwrap()).exists();
    assert!(!there(&f.dir, &given_up));
    assert!(there(&f.dir, &cut_short));
    let input = json!({ "input": "password", "attempt": given_up, "value": "secret" });
    assert!(f.run("chat.signIn", input).await.is_err());

    let Fixture {
        chats, server, dir, ..
    } = f;
    drop(chats);
    let f = start(dir, server).await;
    let accounts = f.chats.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].id, account);
    assert!(!there(&f.dir, &cut_short));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_account_on_a_missing_service_is_kept_and_says_why() {
    let f = Fixture::new().await;
    f.sign_in().await;
    let accounts = Accounts::open(f.dir.join("chat"), KEY.into()).unwrap();
    let (id, store) = accounts.create("elsewhere").unwrap();
    store.set_meta(NAME, "Ada").unwrap();
    drop(store);
    let Fixture {
        chats, server, dir, ..
    } = f;
    drop(chats);
    let f = start(dir, server).await;
    let accounts = f.chats.accounts().await.unwrap();
    assert_eq!(accounts.len(), 2);
    let missing = accounts.iter().find(|account| account.id == id).unwrap();
    assert_eq!(missing.problem, "no elsewhere here");
    // What is in it still disappears on time.
    let account = f.chats.account(&id).unwrap();
    let expiring = account.expiring.as_ref().unwrap();
    assert!(!expiring.is_finished());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_same_account_is_not_added_twice() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    let (attempt, _) = f.chats.begin_sign_in("fake").await.unwrap();
    let password = AuthInput::Password("secret".into());
    let err = f.chats.continue_sign_in(&attempt, password).await;
    assert_eq!(
        err.unwrap_err().to_string(),
        "This account has already been added"
    );
    let accounts = f.chats.accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].id, account);
    assert_eq!(f.chats.accounts.list().unwrap(), [account.as_str()]);
}

/// Its session can't be ended, so removing it is for the user to decide.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_account_that_cannot_start_is_not_removed_without_asking() {
    let f = Fixture::new().await;
    let accounts = Accounts::open(f.dir.join("chat"), KEY.into()).unwrap();
    let (id, store) = accounts.create("elsewhere").unwrap();
    drop(store);
    f.chats.open(&id).await.unwrap();
    let err = f.chats.sign_out(&id, false).await.unwrap_err();
    assert_eq!(err.to_string(), "no elsewhere here");
    assert_eq!(accounts.list().unwrap(), [id.as_str()]);
    f.chats.sign_out(&id, true).await.unwrap();
    assert!(accounts.list().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn giving_up_while_being_let_in_ends_the_session() {
    let f = Fixture::new().await;
    let (id, _) = f.chats.begin_sign_in("fake").await.unwrap();
    let slow = f.server.slow.lock().await;
    let held_up = || f.server.held_up.load(Ordering::SeqCst) == 1;
    let answer = f
        .chats
        .continue_sign_in(&id, AuthInput::Password("secret".into()));
    let give_up = async {
        eventually("the answer is on its way", held_up).await;
        let cancel = f.chats.cancel_sign_in(&id);
        let release = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            drop(slow);
        };
        tokio::join!(cancel, release).0
    };
    let (answered, given_up) = tokio::join!(answer, give_up);
    assert!(answered.is_err());
    given_up.unwrap();
    assert_eq!(f.server.signed_out.load(Ordering::SeqCst), 1);
    assert!(f.chats.accounts().await.unwrap().is_empty());
    assert!(!f.dir.join("chat").join(&id).exists());
}

/// On a phone, say, just before the window was closed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn giving_up_after_being_let_in_unnoticed_ends_the_session() {
    let f = Fixture::new().await;
    let (id, _) = f.chats.begin_sign_in("fake").await.unwrap();
    f.chats.cancel_sign_in(&id).await.unwrap();
    assert_eq!(f.server.signed_out.load(Ordering::SeqCst), 1);
    assert!(!f.dir.join("chat").join(&id).exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_nobody_goes_on_with_is_given_up() {
    let f = Fixture::new().await;
    let (id, _) = f.chats.begin_sign_in("fake").await.unwrap();
    f.chats.expire_sign_ins(Duration::from_secs(60)).await;
    assert!(f.dir.join("chat").join(&id).exists());
    f.chats.expire_sign_ins(Duration::ZERO).await;
    assert!(!f.dir.join("chat").join(&id).exists());
    let password = AuthInput::Password("secret".into());
    assert!(f.chats.continue_sign_in(&id, password).await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signing_out_does_not_wait_for_history() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    f.server.say("room", "hello");
    f.chat(|chat| chat["unread"] == 1).await;
    let _slow = f.server.slow.lock().await;
    let sign_out = async {
        eventually("the history is on its way", || {
            f.server.held_up.load(Ordering::SeqCst) == 1
        })
        .await;
        f.chats.sign_out(&account, false).await
    };
    let fetch = f.chats.load_history(&account, "room", None, 10);
    let both = async { tokio::join!(fetch, sign_out) };
    let (fetched, signed_out) = tokio::time::timeout(Duration::from_secs(10), both)
        .await
        .unwrap();
    assert!(fetched.is_err());
    signed_out.unwrap();
    assert!(!f.dir.join("chat").join(&account).exists());
}

/// What is missing is pointed at, fetched, and then no longer missing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn holes_in_history_are_shown_and_filled() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    for number in 1..=5 {
        f.server.say("room", &format!("message {number}"));
    }
    let chat = f.chat(|chat| chat["unread"] == 5).await;
    let store = f.chats.store(&account).unwrap();
    let id = chat["id"].as_i64().unwrap();
    let positions: Vec<i64> = store
        .timeline(id, None, 10)
        .unwrap()
        .iter()
        .map(|row| row.position)
        .collect();
    f.server.push(Change::Gap {
        conversation: "room".into(),
        after: Some(positions[3]),
        before: Some(positions[1]),
    });
    let mut flags = Vec::new();
    for _ in 0..500 {
        let messages = f.messages(&chat).await;
        flags = messages
            .iter()
            .map(|message| message["missing_before"] == true)
            .collect();
        if flags.contains(&true) {
            // Everything before the newer end of the hole.
            f.ask(
                "chat.fetch",
                json!({ "account_id": account, "chat_id": id, "before": messages[1]["id"] }),
            )
            .await;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(flags, [false, true, true, false, false]);
    let messages = f.messages(&chat).await;
    assert_eq!(messages.len(), 5);
    assert!(messages.iter().all(|m| m["missing_before"] == false));

    // And in pages.
    let ask = |before: Value| json!({ "account_id": account, "chat_id": id, "limit": 2, "before": before });
    let mut seen = Vec::new();
    let mut next = json!("");
    loop {
        let page = f.ask("chat.messages", ask(next)).await;
        seen.extend(
            page["messages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| text(m).to_string()),
        );
        next = page["next"].clone();
        if next == "" {
            break;
        }
    }
    let all: Vec<_> = (1..=5).rev().map(|n| format!("message {n}")).collect();
    assert_eq!(seen, all);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_message_says_why_and_can_go_again_or_away() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    f.server.say("room", "hello");
    let chat = f.chat(|chat| chat["unread"] == 1).await;
    for (command, left) in [("chat.discard", 1), ("chat.resend", 2)] {
        f.server.refuse.store(true, Ordering::SeqCst);
        f.ask(
            "chat.send",
            json!({ "account_id": account, "chat_id": chat["id"], "text": "hi" }),
        )
        .await;
        f.chat(|chat| chat["last_message"]["state"] == "failed")
            .await;
        let failed = f.messages(&chat).await.remove(0);
        assert_eq!(failed["error"], "not allowed");
        f.ask(
            command,
            json!({ "account_id": account, "message_id": failed["id"] }),
        )
        .await;
        f.chat(|chat| chat["last_message"]["state"] == "ok").await;
        assert_eq!(f.messages(&chat).await.len(), left);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_draft_comes_with_its_chat_until_it_is_sent() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    f.server.say("room", "hello");
    let chat = f.chat(|chat| chat["unread"] == 1).await;
    let hello = f.messages(&chat).await.remove(0);
    let about = json!({
        "account_id": account,
        "chat_id": chat["id"],
        "text": "hi @Grace",
        "reply_to": hello["id"],
        "mentions": [{ "text": "@Grace", "id": "grace" }],
    });
    let page = async || {
        let which = json!({ "account_id": account, "chat_id": chat["id"] });
        f.ask("chat.messages", which).await
    };
    assert_eq!(page().await["draft"], Value::Null);
    f.ask("chat.saveDraft", about.clone()).await;
    let draft = page().await["draft"].clone();
    assert_eq!(draft["text"], about["text"]);
    assert_eq!(draft["mentions"], about["mentions"]);
    assert_eq!(draft["reply_to"]["id"], hello["id"]);
    f.ask("chat.send", about).await;
    assert_eq!(page().await["draft"], Value::Null);
}

/// The session was ended on another device, say.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signing_in_again_brings_the_account_back_with_everything_in_it() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    f.server.say("room", "hello");
    let chat = f.chat(|chat| chat["unread"] == 1).await;
    f.server.refuse.store(true, Ordering::SeqCst);
    f.ask(
        "chat.send",
        json!({ "account_id": account, "chat_id": chat["id"], "text": "hi" }),
    )
    .await;
    f.chat(|chat| chat["last_message"]["state"] == "failed")
        .await;
    let write = |space: &str, value: &[u8]| PrivateWrite {
        space: space.into(),
        key: "key".into(),
        value: Some(value.into()),
    };
    let store = f.chats.store(&account).unwrap();
    store
        .write_private(&[write("session", b"old"), write("hashes", b"kept")])
        .unwrap();

    f.server.end_session();
    let ended = || async { f.ask("chat.accounts", json!({})).await["accounts"][0].clone() };
    for _ in 0..500 {
        if ended().await["signed_out"] == true {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(ended().await["signed_out"], true);

    f.server.ended.store(false, Ordering::SeqCst);
    let (attempt, _) = f.chats.begin_sign_in("fake").await.unwrap();
    let new = f.chats.sign_ins()[&attempt].0.clone();
    let new = new.lock().await.as_ref().unwrap().store.clone();
    new.write_private(&[write("session", b"new")]).unwrap();
    drop(new);
    let password = AuthInput::Password("secret".into());
    let (id, _) = f.chats.continue_sign_in(&attempt, password).await.unwrap();
    assert_eq!(id, account);
    assert_eq!(f.chats.accounts.list().unwrap(), [account.as_str()]);
    assert_eq!(ended().await["signed_out"], false);
    let store = f.chats.store(&account).unwrap();
    let kept = |space| store.private(space, "key").unwrap().unwrap();
    assert_eq!(
        (kept("session"), kept("hashes")),
        (b"new".to_vec(), b"kept".to_vec())
    );

    // What couldn't be sent can go now, and what comes is heard.
    f.server.say("room", "welcome back");
    let failed = f.messages(&chat).await;
    let failed = failed.iter().find(|m| m["state"] == "failed").unwrap();
    f.ask(
        "chat.resend",
        json!({ "account_id": account, "message_id": failed["id"] }),
    )
    .await;
    for _ in 0..500 {
        let messages = f.messages(&chat).await;
        if messages.len() == 3 && messages.iter().all(|m| m["state"] == "ok") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the account never came back");
}

/// Meron went away between signing in and handing the session over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_session_reaches_its_account_after_a_crash() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    let accounts = Accounts::open(f.dir.join("chat"), KEY.into()).unwrap();
    let write = |value: &[u8]| PrivateWrite {
        space: "session".into(),
        key: "key".into(),
        value: Some(value.into()),
    };
    let store = f.chats.store(&account).unwrap();
    store.write_private(&[write(b"old")]).unwrap();
    drop(store);
    let (id, new) = accounts.create("fake").unwrap();
    new.write_private(&[write(b"new")]).unwrap();
    new.set_meta(JOINS, &account).unwrap();
    // Handing it over again must not undo what the session has done since.
    drop(new);
    let Fixture {
        chats, server, dir, ..
    } = f;
    drop(chats);
    let f = start(dir, server).await;
    assert_eq!(accounts.list().unwrap(), [account.as_str()]);
    let store = f.chats.store(&account).unwrap();
    assert_eq!(store.private("session", "key").unwrap().unwrap(), b"new");
    let (_, new) = accounts.create("fake").unwrap();
    new.write_private(&[write(b"stale")]).unwrap();
    store.adopt_session(&new, &id, |_| true).unwrap();
    assert_eq!(store.private("session", "key").unwrap().unwrap(), b"new");
    drop((new, store));

    // Or before it could look whether the account is here.
    accounts.remove(&id).ok();
    for id in accounts.list().unwrap() {
        if id != account {
            accounts.remove(&id).unwrap();
        }
    }
    let (_, new) = accounts.create("fake").unwrap();
    new.write_private(&[write(b"newer")]).unwrap();
    new.set_meta(ADDING, &format!("for {account}")).unwrap();
    new.set_meta(NAME, "Ada").unwrap();
    // This one's person is here too, with a session that works.
    let (_, second) = accounts.create("fake").unwrap();
    second.write_private(&[write(b"second")]).unwrap();
    second.set_meta(ADDING, "for ").unwrap();
    second.set_meta(NAME, "Ada").unwrap();
    drop((new, second));
    let Fixture {
        chats, server, dir, ..
    } = f;
    drop(chats);
    let f = start(dir, server).await;
    eventually("the second session is ended", || {
        accounts.list().unwrap() == [account.as_str()]
    })
    .await;
    let store = f.chats.store(&account).unwrap();
    assert_eq!(store.private("session", "key").unwrap().unwrap(), b"newer");
    drop(store);

    // The account was removed before its second session could be ended.
    f.chats.sign_out(&account, true).await.unwrap();
    let (_, second) = accounts.create("fake").unwrap();
    second.set_meta(ADDING, DUPLICATE).unwrap();
    second.set_meta(NAME, "Ada").unwrap();
    drop(second);
    let Fixture {
        chats, server, dir, ..
    } = f;
    drop(chats);
    let f = start(dir, server).await;
    assert!(f.chats.accounts().await.unwrap().is_empty());
    eventually("it is ended all the same", || {
        accounts.list().unwrap().is_empty()
    })
    .await;
}

fn arrivals(f: &Fixture) -> Vec<(usize, String)> {
    let news = f.news.lock().unwrap();
    news.iter()
        .filter_map(|news| match news {
            News::Arrived { count, text, .. } => Some((*count, text.clone())),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unread_messages_are_announced_until_they_are_read() {
    let f = Fixture::new().await;
    // What was there before is no news.
    f.server.say("room", "long ago");
    let account = f.sign_in().await;
    let chat = f.chat(|chat| chat["unread"] == 1).await;
    let id = chat["id"].as_i64().unwrap();
    f.server.say_now("room", "hello");
    eventually("hello is announced", || {
        arrivals(&f) == [(1, "hello".to_string())]
    })
    .await;
    f.server.say_now("room", "anyone?");
    eventually("so is the next", || arrivals(&f).len() == 2).await;
    assert_eq!(arrivals(&f)[1], (2, "anyone?".to_string()));

    let deleted = f.messages(&chat).await.remove(0);
    let settled = |left: usize, until: &Value| {
        f.news.lock().unwrap().iter().any(|news| match news {
            News::Settled {
                chat,
                left: ids,
                until: last,
                ..
            } => *chat == id && ids.len() == left && Some(*last) == until.as_i64(),
            _ => false,
        })
    };
    assert!(!settled(0, &deleted["id"]));

    // The words of one that is deleted leave the screen.
    let store = f.chats.store(&account).unwrap();
    let row = store.message(deleted["id"].as_i64().unwrap());
    let refs = row.unwrap().unwrap().refs;
    f.server.push(Change::Deleted(refs));
    eventually("it is known to be gone", || settled(1, &deleted["id"])).await;
    let newest = f.messages(&chat).await.remove(0);
    f.ask(
        "chat.markRead",
        json!({ "account_id": account, "message_id": newest["id"] }),
    )
    .await;
    eventually("reading them ends it", || settled(0, &newest["id"])).await;

    // One read right away, as in an open chat, isn't announced, nor is one in
    // a muted chat.
    f.server.say_now("room", "quick");
    f.chat(|chat| chat["unread"] == 1).await;
    let newest = f.messages(&chat).await.remove(0);
    f.ask(
        "chat.markRead",
        json!({ "account_id": account, "message_id": newest["id"] }),
    )
    .await;
    f.server.push(Change::Conversation(ConversationPatch {
        muted_until: Some(i64::MAX),
        ..ConversationPatch::new("busy")
    }));
    f.server.say_now("busy", "buy this");
    tokio::time::sleep(ANNOUNCE_AFTER + Duration::from_millis(500)).await;
    assert_eq!(arrivals(&f).len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_was_announced_before_a_restart_is_settled_after_it() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    f.server.say_now("room", "hello");
    eventually("hello is announced", || arrivals(&f).len() == 1).await;
    let Fixture {
        chats, server, dir, ..
    } = f;
    drop(chats);
    let f = start(dir, server).await;
    let chat = f.chat(|chat| chat["unread"] == 1).await;
    let hello = f.messages(&chat).await.remove(0);
    f.ask(
        "chat.markRead",
        json!({ "account_id": account, "message_id": hello["id"] }),
    )
    .await;
    let settled = News::Settled {
        account,
        chat: chat["id"].as_i64().unwrap(),
        left: Vec::new(),
        until: hello["id"].as_i64().unwrap(),
    };
    eventually("reading it ends it", || {
        f.news.lock().unwrap().contains(&settled)
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_account_has_a_background_of_its_own() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    let now = async || f.ask("chat.accounts", json!({})).await["accounts"][0]["wallpaper"].clone();
    assert_eq!(now().await, Value::Null);
    let grid = json!({ "kind": "preset", "presetId": "grid" });
    let params = json!({ "account_id": account, "wallpaper": grid });
    f.ask("chat.setAccount", params).await;
    assert_eq!(now().await, grid);
    // Anything else about the account leaves it.
    f.ask(
        "chat.setAccount",
        json!({ "account_id": account, "muted": true }),
    )
    .await;
    assert_eq!(now().await, grid);
    let elsewhere = json!({ "kind": "custom", "url": "https://example.com/w.png" });
    let params = json!({ "account_id": account, "wallpaper": elsewhere });
    assert!(f.run("chat.setAccount", params).await.is_err());
    assert_eq!(now().await, grid);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_muted_account_is_quiet() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    f.server.say_now("room", "hello");
    eventually("hello is announced", || arrivals(&f).len() == 1).await;
    let mute = async |f: &Fixture, muted: bool| {
        let params = json!({ "account_id": account, "muted": muted });
        f.ask("chat.setAccount", params).await;
        f.ask("chat.accounts", json!({})).await["accounts"][0]["muted"].clone()
    };
    assert_eq!(mute(&f, true).await, true);
    // What is on screen goes.
    let settled = News::Settled {
        account: account.clone(),
        chat: 0,
        left: Vec::new(),
        until: 0,
    };
    eventually("the notification goes", || {
        f.news.lock().unwrap().contains(&settled)
    })
    .await;
    f.server.say_now("room", "psst");
    // It is there, and counts.
    f.chat(|chat| chat["unread"] == 2).await;
    tokio::time::sleep(ANNOUNCE_AFTER + Duration::from_millis(500)).await;
    assert_eq!(arrivals(&f).len(), 1);

    // Those left out aren't counted with what comes later, not even one that
    // came just now.
    f.server.say_now("room", "quick");
    f.chat(|chat| chat["unread"] == 3).await;
    assert_eq!(mute(&f, false).await, false);
    tokio::time::sleep(ANNOUNCE_AFTER + Duration::from_millis(500)).await;
    assert_eq!(arrivals(&f).len(), 1);
    f.server.say_now("room", "now then");
    eventually("the next is announced", || arrivals(&f).len() == 2).await;
    assert_eq!(arrivals(&f)[1], (1, "now then".to_string()));
    assert_eq!(mute(&f, true).await, true);

    // It stays so the next time.
    let Fixture {
        chats, server, dir, ..
    } = f;
    drop(chats);
    let f = start(dir, server).await;
    let accounts = f.ask("chat.accounts", json!({})).await;
    assert_eq!(accounts["accounts"][0]["muted"], true);
    assert_eq!(mute(&f, false).await, false);
    f.server.say_now("room", "are you there?");
    eventually("it is announced again", || {
        arrivals(&f)
            .iter()
            .any(|(_, text)| text == "are you there?")
    })
    .await;
    assert!(arrivals(&f).iter().all(|(_, text)| text != "psst"));
}

async fn pause(f: &Fixture, account: &str, paused: bool) -> Value {
    let params = json!({ "account_id": account, "paused": paused });
    f.ask("chat.setAccount", params).await;
    f.ask("chat.accounts", json!({})).await["accounts"][0].clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paused_account_is_only_read() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    f.server.push(Change::Conversation(ConversationPatch {
        capabilities: Some(Capabilities {
            send: true,
            ..Capabilities::default()
        }),
        ..ConversationPatch::new("room")
    }));
    f.server.say_now("room", "hello");
    eventually("hello is announced", || arrivals(&f).len() == 1).await;
    let chat = f.chat(|chat| chat["unread"] == 1).await;
    let hello = f.messages(&chat).await.remove(0);

    // One is on its way, but there is no answer.
    f.server.lose_send.store(true, Ordering::SeqCst);
    let send = |text: &str| json!({ "account_id": account, "chat_id": chat["id"], "text": text });
    f.ask("chat.send", send("on my way")).await;
    let info = pause(&f, &account, true).await;
    assert_eq!(info["paused"], true);
    assert_eq!(info["problem"], "");
    assert_eq!(info["can_download"], false);
    let settled = News::Settled {
        account: account.clone(),
        chat: 0,
        left: Vec::new(),
        until: 0,
    };
    assert!(f.news.lock().unwrap().contains(&settled));

    // Nothing comes, but what is here can be read and found.
    f.server.say_now("room", "are you there?");
    tokio::time::sleep(ANNOUNCE_AFTER + Duration::from_millis(500)).await;
    let texts = |messages: &[Value]| {
        messages
            .iter()
            .map(|m| text(m).to_string())
            .collect::<Vec<_>>()
    };
    let messages = f.messages(&chat).await;
    assert_eq!(texts(&messages), ["on my way", "hello"]);
    assert_eq!(messages[0]["state"], "pending");
    let found = f.ask("chat.search", json!({ "query": "hello" })).await;
    assert_eq!(found["hits"][0]["message_id"], hello["id"]);

    // Everything else is refused, and says why.
    let of = |more: Value| {
        let mut params = json!({
            "account_id": account, "chat_id": chat["id"], "message_id": hello["id"],
        });
        params
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        params
    };
    for (command, params) in [
        ("chat.send", send("hi")),
        ("chat.edit", of(json!({ "text": "hi" }))),
        ("chat.delete", of(json!({ "for_everyone": true }))),
        ("chat.react", of(json!({ "key": "👍", "added": true }))),
        ("chat.markRead", of(json!({}))),
        ("chat.resend", of(json!({}))),
        ("chat.fetch", of(json!({ "before": 0 }))),
        ("chat.members", of(json!({ "typed": "" }))),
        ("chat.set", of(json!({ "muted": true }))),
        ("chat.leave", of(json!({}))),
        ("chat.join", of(json!({ "address": "room" }))),
        ("chat.writeTo", of(json!({ "actor": "bob" }))),
        ("chat.verify", of(json!({ "input": "start" }))),
    ] {
        let err = f.run(command, params).await.unwrap_err();
        assert_eq!(err.to_string(), IS_PAUSED, "{command}");
    }

    // It is still there to be the same one, and stays paused the next time.
    let begin = json!({ "input": "start", "service": "fake" });
    let step = f.ask("chat.signIn", begin).await;
    let answer = json!({ "input": "password", "attempt": step["attempt"], "value": "secret" });
    assert!(f.run("chat.signIn", answer).await.is_err());
    let Fixture {
        chats, server, dir, ..
    } = f;
    drop(chats);
    let f = start(dir, server).await;
    let accounts = f.ask("chat.accounts", json!({})).await;
    assert_eq!(accounts["accounts"][0]["paused"], true);
    assert_eq!(texts(&f.messages(&chat).await), ["on my way", "hello"]);
    assert!(
        !f.server.contents()["room"]
            .iter()
            .any(|(_, text)| text == "on my way")
    );

    // Then all of it goes on.
    let info = pause(&f, &account, false).await;
    assert_eq!(info["paused"], false);
    assert_eq!(info["can_download"], true);
    for _ in 0..500 {
        let messages = f.messages(&chat).await;
        if messages.len() == 3 && messages.iter().all(|message| message["state"] == "ok") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let mut all = texts(&f.messages(&chat).await);
    all.sort();
    assert_eq!(all, ["are you there?", "hello", "on my way"]);
    let sent = f.server.contents()["room"].clone();
    assert_eq!(
        sent.iter().filter(|(_, text)| text == "on my way").count(),
        1
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paused_account_keeps_its_newest_name() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    *f.server.called.lock().unwrap() = Some("Ada Example".into());
    assert_eq!(pause(&f, &account, true).await["name"], "Ada Example");
    let Fixture {
        chats, server, dir, ..
    } = f;
    drop(chats);
    let f = start(dir, server).await;
    let accounts = f.ask("chat.accounts", json!({})).await;
    assert_eq!(accounts["accounts"][0]["name"], "Ada Example");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paused_account_lets_go_of_its_connection() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    f.server.say("room", "hello");
    let chat = f.chat(|chat| chat["unread"] == 1).await;
    let hello = f.messages(&chat).await.remove(0);
    let adapter = {
        let account = f.chats.account(&account).unwrap();
        Arc::downgrade(account.adapter.as_ref().unwrap())
    };

    // Whoever waits for the service is told, rather than kept.
    let slow = f.server.slow.lock().await;
    let waiting = {
        let chats = f.chats.clone();
        let params = json!({ "account_id": account, "chat_id": chat["id"], "before": hello["id"] });
        tokio::spawn(async move { run(&chats, "chat.fetch", &params).await })
    };
    eventually("history is held up", || {
        f.server.held_up.load(Ordering::SeqCst) == 1
    })
    .await;
    pause(&f, &account, true).await;
    let err = waiting.await.unwrap().unwrap_err();
    assert_eq!(err.to_string(), IS_PAUSED);
    drop(slow);
    eventually("nothing holds the connection", || {
        adapter.upgrade().is_none()
    })
    .await;

    // It can still be signed out, which the service hears of, and isn't started
    // while that goes on.
    let slow = f.server.slow_sign_out.lock().await;
    let leaving = {
        let chats = f.chats.clone();
        let params = json!({ "account_id": account });
        tokio::spawn(async move { run(&chats, "chat.signOut", &params).await })
    };
    eventually("signing out is held up", || {
        f.server.signed_out.load(Ordering::SeqCst) == 1
    })
    .await;
    let resume = json!({ "account_id": account, "paused": false });
    assert!(f.run("chat.setAccount", resume).await.is_err());
    drop(slow);
    leaving.await.unwrap().unwrap();
    assert_eq!(f.server.signed_out.load(Ordering::SeqCst), 1);
    assert!(f.chats.accounts().await.unwrap().is_empty());
    assert!(!f.dir.join("chat").join(&account).exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_quoted_photo_says_so_and_comes_along() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    let photo = Media {
        kind: MediaKind::Photo,
        source: "a tree".into(),
        name: String::new(),
        mime: "image/jpeg".into(),
        size: 6,
        width: 30,
        height: 20,
        duration_ms: 0,
        spoiler: false,
    };
    f.server.push(Change::Message(RemoteMessage {
        sender: Some("grace".into()),
        refs: vec![RemoteRef::new("", "1")],
        ..RemoteMessage::new(
            "room",
            1,
            now_ms(),
            Content {
                media: vec![photo],
                ..Content::default()
            },
        )
    }));
    f.server.push(Change::Message(RemoteMessage {
        sender: Some("grace".into()),
        refs: vec![RemoteRef::new("", "2")],
        reply_to: Some(RemoteRef::new("", "1")),
        ..RemoteMessage::new("room", 2, now_ms(), Content::text("nice"))
    }));
    let chat = f.chat(|chat| chat["last_message"]["text"] == "nice").await;
    let quote = f.messages(&chat).await[0]["reply_to"].clone();
    assert_eq!(
        (&quote["text"], &quote["kind"]),
        (&json!(""), &json!("photo"))
    );
    assert_eq!(quote["media"]["file"], "");
    let ask = json!({
        "account_id": account, "message_id": quote["message_id"], "index": 0,
        "id": quote["media"]["id"],
    });
    // Several quotes of it can ask at once.
    let (file, again) = tokio::join!(
        f.ask("chat.download", ask.clone()),
        f.ask("chat.download", ask)
    );
    assert_eq!(file, again);
    assert_eq!(f.server.fetched.load(Ordering::SeqCst), 1);
    let quote = f.messages(&chat).await[0]["reply_to"].clone();
    assert_eq!(quote["media"]["file"], file["file"]);
    assert_eq!(quote["media"]["spoiler"], false);

    // Quoted in another chat, a stranger's is as covered as in theirs.
    f.server.push(Change::Conversation(ConversationPatch {
        requested: Some(true),
        ..ConversationPatch::new("room")
    }));
    f.server.push(Change::Message(RemoteMessage {
        sender: Some("grace".into()),
        refs: vec![RemoteRef::new("", "3")],
        reply_to: Some(RemoteRef::new("", "1")),
        ..RemoteMessage::new("other", 3, now_ms(), Content::text("see"))
    }));
    let store = f.chats.store(&account).unwrap();
    eventually("the other chat is here", || {
        store.is_request("room").unwrap() == Some(true)
            && store
                .message_id(&RemoteRef::new("", "3"))
                .unwrap()
                .is_some()
    })
    .await;
    let other = store.conversation_id("other").unwrap();
    let other = json!({ "account_id": account, "id": other });
    let quote = f.messages(&other).await[0]["reply_to"].clone();
    assert_eq!(quote["kind"], "photo");
    assert_eq!(quote["media"]["spoiler"], true);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn attachments_are_fetched_and_sent() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    let mut message = RemoteMessage {
        sender: Some("grace".into()),
        refs: vec![RemoteRef::new("", "1")],
        ..RemoteMessage::new("room", 1, now_ms(), Content::text("look"))
    };
    message.content.media.push(Media {
        kind: MediaKind::Photo,
        source: "a tree".into(),
        name: String::new(),
        mime: "image/jpeg".into(),
        size: 6,
        width: 30,
        height: 20,
        duration_ms: 0,
        spoiler: false,
    });
    f.server.push(Change::Message(message));
    let chat = f.chat(|chat| chat["last_message"]["text"] == "look").await;
    let shown = f.messages(&chat).await.remove(0);
    assert_eq!(shown["media"][0]["width"], 30);
    assert_eq!(shown["media"][0]["file"], "");
    let ask = json!({ "account_id": account, "message_id": shown["id"], "index": 0, "id": shown["media"][0]["id"] });
    let other = json!({ "account_id": account, "message_id": shown["id"], "index": 0, "id": "x" });
    f.run("chat.download", other).await.unwrap_err();
    let answer = f.ask("chat.download", ask).await;
    let key = answer["file"].as_str().unwrap().to_string();
    assert_eq!(f.messages(&chat).await[0]["media"][0]["file"], key);
    let name = key.strip_prefix(&format!("chats/{account}/")).unwrap();
    let folder = f.dir.join("chat").join(&account).join("files");
    assert_eq!(std::fs::read(folder.join(name)).unwrap(), b"a tree");
    let missing =
        json!({ "account_id": account, "message_id": shown["id"], "index": 1, "id": "x" });
    f.run("chat.download", missing).await.unwrap_err();

    let paths = ["one.txt", "two.txt"].map(|name| {
        let path = f.dir.join(name);
        std::fs::write(&path, name).unwrap();
        json!({ "path": path, "name": name, "mime": "text/plain" })
    });
    let send = |text: &str, files: Value| json!({ "account_id": account, "chat_id": chat["id"], "text": text, "files": files });
    f.run("chat.send", send("", json!([]))).await.unwrap_err();
    let gone = json!([paths[0], { "path": f.dir.join("gone"), "name": "gone", "mime": "" }]);
    f.run("chat.send", send("hi", gone)).await.unwrap_err();
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    assert_eq!(f.messages(&chat).await.len(), 1);
    f.ask("chat.send", send("both", json!(paths))).await;
    f.ask("chat.send", send(&"long ".repeat(300), json!([paths[0]])))
        .await;
    let sent = f.messages(&chat).await;
    let parts: Vec<_> = sent
        .iter()
        .rev()
        .skip(1)
        .map(|message| {
            let words = message["runs"].as_array().unwrap().len();
            (words, message["media"][0]["name"].as_str().unwrap_or(""))
        })
        .collect();
    assert_eq!(
        parts,
        [(1, "one.txt"), (0, "two.txt"), (1, ""), (0, "one.txt")]
    );

    // An answer to a message in a thread is there as a whole.
    f.server.push(Change::Message(RemoteMessage {
        refs: vec![RemoteRef::new("", "in a thread")],
        thread: Some("7".into()),
        ..RemoteMessage::new("room", 1 << 40, 1 << 40, Content::text("in a thread"))
    }));
    let store = f.chats.store(&account).unwrap();
    let id = chat["id"].as_i64().unwrap();
    let thread = || store.timeline_of(id, "7", None, 10).unwrap();
    eventually("it is here", || thread().len() == 1).await;
    let mut answer = send("both", json!(paths));
    answer["reply_to"] = json!(thread()[0].id);
    f.ask("chat.send", answer).await;
    assert_eq!(thread().len(), 3);

    // Only a sound can be a voice message.
    let mut voices = paths.clone();
    voices[0]["mime"] = json!("audio/mp4");
    for file in &mut voices {
        file["voice"] = json!(true);
        file["duration_ms"] = json!(1500);
    }
    let before = f.messages(&chat).await;
    f.ask("chat.send", send("", json!(voices))).await;
    // Once sent, they move from the end to before the message in the thread.
    let mut sent = f.messages(&chat).await;
    sent.retain(|message| before.iter().all(|old| old["id"] != message["id"]));
    let kinds: Vec<_> = sent
        .iter()
        .rev()
        .map(|message| message["media"][0]["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["voice", "file"]);
    assert_eq!(sent[1]["media"][0]["duration_ms"], 1500);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_account_has_the_picture_it_has_on_the_service() {
    const JPEG: &[u8] = &[0xff, 0xd8, 0xff, 1];
    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 1];
    let mut f = Fixture::new().await;
    let put = |f: &Fixture, id: &str, image: &[u8]| {
        *f.server.picture.lock().unwrap() = Some((id.into(), image.to_vec()));
    };
    put(&f, "first", JPEG);
    let account = f.sign_in().await;
    let shown = async |f: &Fixture| f.chats.accounts().await.unwrap().remove(0).avatar;
    let folder = |f: &Fixture| f.dir.join("chat").join(&account).join("files");
    // Asked for again at each start.
    for (image, extension) in [(JPEG, "jpg"), (PNG, "png")] {
        let mut avatar = String::new();
        for _ in 0..500 {
            avatar = shown(&f).await;
            if avatar.ends_with(extension) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let name = avatar.strip_prefix(&format!("chats/{account}/")).unwrap();
        assert!(name.ends_with(extension));
        assert_eq!(std::fs::read(folder(&f).join(name)).unwrap(), image);
        assert_eq!(std::fs::read_dir(folder(&f)).unwrap().count(), 1);

        put(&f, "second", PNG);
        let Fixture {
            chats, server, dir, ..
        } = f;
        drop(chats);
        f = start(dir, server).await;
        // The one there was stays until the new one is here.
        assert!(!shown(&f).await.is_empty());
    }
    *f.server.picture.lock().unwrap() = None;
    let Fixture {
        chats, server, dir, ..
    } = f;
    drop(chats);
    let f = start(dir, server).await;
    for _ in 0..500 {
        if shown(&f).await.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(shown(&f).await, "");
    assert_eq!(std::fs::read_dir(folder(&f)).unwrap().count(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_is_muted_and_left() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    let accounts = f.ask("chat.accounts", json!({})).await;
    let offers = &accounts["accounts"][0];
    assert_eq!(
        [&offers["can_mute"], &offers["can_pin"]],
        [&json!(true), &json!(false)]
    );
    f.server.say("room", "hello");
    let chat = f.chat(|chat| chat["unread"] == 1).await;
    assert_eq!(chat["joined"], true);
    let of = |more: Value| {
        let mut params = json!({ "account_id": account, "chat_id": chat["id"] });
        for (key, value) in more.as_object().unwrap() {
            params[key] = value.clone();
        }
        params
    };
    f.ask("chat.set", of(json!({ "muted": true }))).await;
    f.chat(|chat| chat["muted"] == true).await;
    assert!(
        f.run("chat.set", of(json!({ "muted": "yes" })))
            .await
            .is_err()
    );
    let pin = f.run("chat.set", of(json!({ "pinned": true }))).await;
    assert_eq!(pin.unwrap_err().to_string(), "not here");
    f.ask("chat.leave", of(json!({}))).await;
    for _ in 0..500 {
        let list = f.ask("chat.list", json!({})).await;
        if list["chats"] == json!([]) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the chat is still there");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_written_has_formatting_and_mentions() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    f.server.push(Change::Actor(ActorPatch {
        name: Some("Cleo".into()),
        ..ActorPatch::new("cleo")
    }));
    f.server.push(Change::Message(RemoteMessage {
        refs: vec![RemoteRef::new("other", "o1")],
        sender: Some("cleo".into()),
        ..RemoteMessage::new("other", 1, 1000, Content::text("I'm here"))
    }));
    f.server.say("room", "hello");
    let chat = f.chat(|chat| chat["last_message"]["text"] == "hello").await;
    let members = async |chat: &Value, typed: &str| {
        let params = json!({ "account_id": account, "chat_id": chat["id"], "typed": typed });
        let found = f.ask("chat.members", params).await;
        let found = found["members"].as_array().unwrap().clone();
        let found = found
            .iter()
            .map(|one| (one["id"].clone(), one["text"].clone()));
        found.collect::<Vec<_>>()
    };
    let bob = (json!("bob"), json!("@Bob B"));
    assert_eq!(
        members(&chat, "bo").await,
        [(json!("u3"), json!("@Bo_b_")), bob.clone()]
    );
    assert_eq!(members(&chat, "bob").await, [bob]);
    assert_eq!(members(&chat, "ada").await, []);
    // Where the service doesn't say, those who wrote will do.
    let list = f.ask("chat.list", json!({})).await;
    let list = list["chats"].as_array().unwrap();
    let other = list.iter().find(|other| other["id"] != chat["id"]).unwrap();
    assert_eq!(members(other, "c").await, [(json!("cleo"), json!("@Cleo"))]);

    // Everybody, this account first.
    let of = |typed: &str| json!({ "account_id": account, "chat_id": chat["id"], "typed": typed, "all": true });
    let found = f.ask("chat.members", of("")).await;
    assert_eq!(found["complete"], true);
    let found = found["members"].as_array().unwrap().clone();
    let of_each = |name: &str| {
        found
            .iter()
            .map(|one| one[name].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(of_each("actor"), ["me", "u3", "bob"]);
    assert_eq!(of_each("is_self"), [true, false, false]);
    let found = f.ask("chat.members", of("BOB")).await;
    assert_eq!(found["members"][0]["name"], "Bob B");
    // Nobody is made up where the service doesn't say.
    let unknown = json!({ "account_id": account, "chat_id": other["id"], "all": true });
    assert!(f.run("chat.members", unknown).await.is_err());

    let write = |actor: &str| json!({ "account_id": account, "actor": actor });
    let with = f.ask("chat.writeTo", write("bob")).await["chat_id"].clone();
    assert!(with.as_i64().unwrap() > 0);
    assert_eq!(f.ask("chat.writeTo", write("bob")).await["chat_id"], with);
    let me = f.run("chat.writeTo", write("me")).await.unwrap_err();
    assert_eq!(me.to_string(), "That is you.");

    let send = json!({
        "account_id": account, "chat_id": chat["id"], "markup": true,
        "text": "**hi @Bo_b_**, see [this](https://x.org)",
        "mentions": [{ "text": "@Bo_b_", "id": "u3" }],
    });
    let sent = f.ask("chat.send", send.clone()).await["message_id"].clone();
    let look = async |done: &dyn Fn(&Value) -> bool| {
        for _ in 0..500 {
            let messages = f.messages(&chat).await;
            let found = messages
                .into_iter()
                .find(|message| message["id"] == sent)
                .unwrap();
            if done(&found) {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("it never got there");
    };
    let message = look(&|message| message["state"] == "ok").await;
    assert_eq!(message["source"], send["text"]);
    let runs = |message: &Value| -> Vec<(String, String)> {
        let runs = message["runs"].as_array().unwrap().iter();
        let runs = runs.map(|run| {
            let styles = run["styles"].as_array().unwrap().iter();
            let styles: Vec<_> = styles.map(|style| style.as_str().unwrap()).collect();
            (run["text"].as_str().unwrap().to_string(), styles.join(" "))
        });
        runs.collect()
    };
    let run = |text: &str, styles: &str| (text.to_string(), styles.to_string());
    assert_eq!(
        runs(&message),
        [
            run("hi ", "bold"),
            run("@Bo_b_", "bold mention"),
            run(", see ", ""),
            run("this", "link")
        ]
    );

    // Whom it mentioned already needn't be said again.
    let edit = json!({
        "account_id": account, "message_id": sent, "markup": true,
        "text": "hi @Bo_b_ and @Bob B, _see_ [this](https://x.org)",
        "mentions": [{ "text": "@Bob B", "id": "bob" }],
    });
    f.ask("chat.edit", edit.clone()).await;
    let message = look(&|message| message["source"] == edit["text"]).await;
    let mentions = runs(&message).into_iter().filter(|run| run.1 == "mention");
    assert_eq!(mentions.count(), 2);

    // As it is, for those who don't ask for more.
    let plain = json!({ "account_id": account, "chat_id": chat["id"], "text": "**a**" });
    let id = f.ask("chat.send", plain).await["message_id"].clone();
    let messages = f.messages(&chat).await;
    let message = messages.iter().find(|message| message["id"] == id).unwrap();
    assert_eq!((text(message), &message["source"]), ("**a**", &json!("")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn people_and_chats_have_their_pictures() {
    const JPEG: &[u8] = &[0xff, 0xd8, 0xff, 1];
    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 1];
    let f = Fixture::new().await;
    let put = |f: &Fixture, of: &str, id: &str, image: &[u8]| {
        let face = (id.to_string(), image.to_vec());
        f.server.faces.lock().unwrap().insert(of.into(), face);
    };
    let account = f.sign_in().await;
    put(&f, "room", "r1", JPEG);
    put(&f, "grace", "g1", PNG);
    // Only there one needs to see who writes.
    f.server.push(Change::Conversation(ConversationPatch {
        kind: Some(ConversationKind::Group),
        ..ConversationPatch::new("room")
    }));
    f.server.say("room", "hello");
    let folder = f.dir.join("chat").join(&account).join("files");
    let read = |shown: &Value| {
        let name = shown.as_str().unwrap();
        let name = name.strip_prefix(&format!("chats/{account}/")).unwrap();
        std::fs::read(folder.join(name)).unwrap()
    };
    let chat = f.chat(|chat| chat["avatar"] != "").await;
    assert_eq!(read(&chat["avatar"]), JPEG);
    let sender = async |f: &Fixture, check: &dyn Fn(&str) -> bool| {
        for _ in 0..500 {
            let shown = f.messages(&chat).await.remove(0)["sender_avatar"].clone();
            if check(shown.as_str().unwrap()) {
                return shown;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the picture never came");
    };
    let first = sender(&f, &|shown| !shown.is_empty()).await;
    assert_eq!(read(&first), PNG);
    // Asked once, however often it is shown.
    f.messages(&chat).await;
    f.ask("chat.list", json!({})).await;
    let asked = std::mem::take(&mut *f.server.asked.lock().unwrap());
    assert_eq!(asked.iter().filter(|name| *name == "room").count(), 1);
    assert_eq!(asked.iter().filter(|name| *name == "grace").count(), 1);

    // It stays until the new one is here, and goes when there is none.
    put(&f, "grace", "g2", JPEG);
    f.server.push(Change::Picture {
        of: "grace".into(),
        source: Some("g2".into()),
    });
    let second = sender(&f, &|shown| shown != first.as_str().unwrap()).await;
    assert_eq!(read(&second), JPEG);
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);

    // One that is said to be there while another is fetched comes by itself.
    let says = |id: &str| Change::Picture {
        of: "grace".into(),
        source: Some(id.into()),
    };
    let store = f.chats.store(&account).unwrap();
    let is = |id: &str, here: &str| {
        store.picture_source("grace").unwrap() == (Some(id.into()), here.into())
    };
    put(&f, "grace", "g4", PNG);
    f.server.push(says("g3"));
    eventually("it is said", || is("g3", "g2")).await;
    *f.server.meanwhile.lock().unwrap() = Some(says("g4"));
    f.messages(&chat).await;
    eventually("the newest is here", || is("g4", "g4")).await;
    drop(store);

    f.server.push(Change::Picture {
        of: "grace".into(),
        source: Some(String::new()),
    });
    sender(&f, &str::is_empty).await;
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);

    // One that got lost is fetched again. Otherwise it is kept for next time.
    std::fs::remove_dir_all(&folder).unwrap();
    let Fixture {
        chats, server, dir, ..
    } = f;
    drop(chats);
    let f = start(dir, server).await;
    let again = f.chat(|chat| chat["avatar"] != "").await;
    assert_eq!(read(&again["avatar"]), JPEG);
    let Fixture {
        chats, server, dir, ..
    } = f;
    drop(chats);
    server.asked.lock().unwrap().clear();
    let f = start(dir, server).await;
    let kept = f.chat(|_| true).await;
    assert_eq!(kept["avatar"], again["avatar"]);
    assert!(f.server.asked.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_shows_what_its_link_leads_to() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    let picture = Media {
        kind: MediaKind::Photo,
        source: "a garden".into(),
        name: String::new(),
        mime: "image/jpeg".into(),
        size: 8,
        width: 30,
        height: 20,
        duration_ms: 0,
        spoiler: false,
    };
    let page = LinkPreview {
        title: "Garden".into(),
        picture: Some(picture),
        ..LinkPreview::nothing("https://example.org/garden")
    };
    let url = page.url.clone();
    f.server.pages.lock().unwrap().insert(url.clone(), page);
    f.server.say("room", "see https://example.org/garden.");
    f.server.say("room", "or https://example.org/empty");
    let chat = f.chat(|chat| chat["unread"] == 2).await;
    let asked = |f: &Fixture, url: &str| {
        let asked = f.server.asked.lock().unwrap();
        asked.iter().filter(|link| *link == url).count()
    };
    let mut shown = f.messages(&chat).await;
    for _ in 0..500 {
        if !shown[1]["preview"].is_null() && asked(&f, "https://example.org/empty") > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        shown = f.messages(&chat).await;
    }
    assert_eq!(shown[1]["preview"]["title"], "Garden");
    assert_eq!(shown[0]["preview"], Value::Null);
    let file = &shown[1]["preview"]["picture"]["id"];
    let get =
        json!({ "account_id": account, "message_id": shown[1]["id"], "index": 0, "id": file });
    let key = f.ask("chat.download", get).await["file"].clone();
    let shown = f.messages(&chat).await;
    assert_eq!(shown[1]["preview"]["picture"]["file"], key);

    // The same message again, as when history is loaded, changes nothing.
    f.server.say("room", "that is all");
    let store = f.chats.store(&account).unwrap();
    let id = chat["id"].as_i64().unwrap();
    let rows = || store.timeline(id, None, 10).unwrap();
    eventually("nothing is left to look up", || {
        rows()
            .iter()
            .skip(1)
            .all(|row| row.content.preview.is_some())
    })
    .await;
    f.messages(&chat).await;
    assert_eq!(asked(&f, &url), 1);
    assert_eq!(asked(&f, "https://example.org/empty"), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_ended_account_can_be_signed_in_to_again_from_another_app() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    f.server.say("room", "hello");
    let chat = f.chat(|chat| chat["unread"] == 1).await;
    f.server.end_session();
    let ended = || async { f.ask("chat.accounts", json!({})).await["accounts"][0].clone() };
    for _ in 0..500 {
        if ended().await["signed_out"] == true {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(ended().await["signed_out"], true);

    // What it can't send holds nothing up.
    f.ask(
        "chat.send",
        json!({ "account_id": account, "chat_id": chat["id"], "text": "hi" }),
    )
    .await;
    let done = f.chats.sends_done(Duration::from_secs(30));
    let done = tokio::time::timeout(Duration::from_secs(5), done).await;
    assert!(done.is_ok());

    f.server.ended.store(false, Ordering::SeqCst);
    let (attempt, _) = f.chats.begin_sign_in("fake").await.unwrap();
    // Off to the browser, to allow it there.
    f.chats.set_asleep(true).await;
    let password = AuthInput::Password("secret".into());
    let (id, _) = f.chats.continue_sign_in(&attempt, password).await.unwrap();
    assert_eq!(id, account);
    f.chats.set_asleep(false).await;
    assert_eq!(ended().await["signed_out"], false);
    assert_eq!(f.chats.accounts.list().unwrap(), [account.as_str()]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_account_that_stays_after_all_connects_anew_if_it_was_to() {
    let f = Fixture::new().await;
    let id = f.sign_in().await;
    let before = Arc::downgrade(&f.chats.account(&id).unwrap());
    f.server.refuse_sign_out.store(true, Ordering::SeqCst);
    let slow = f.server.slow_sign_out.lock().await;
    let (chats, account) = (f.chats.clone(), id.clone());
    let leaving = tokio::spawn(async move { chats.sign_out(&account, false).await });
    eventually("it is being signed out", || {
        f.server.signed_out.load(Ordering::SeqCst) == 1
    })
    .await;
    {
        let _adding = f.chats.adding.lock().await;
        f.chats.restart_all().await;
    }
    // Its connection is what says so.
    assert!(before.upgrade().is_some());
    drop(slow);
    leaving.await.unwrap().unwrap_err();
    assert!(before.upgrade().is_none());
    assert_eq!(f.chats.account(&id).unwrap().problem, "");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accounts_asleep_are_disconnected_and_go_on_once_awake() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    f.server.push(Change::Conversation(ConversationPatch {
        capabilities: Some(Capabilities {
            send: true,
            ..Capabilities::default()
        }),
        ..ConversationPatch::new("room")
    }));
    f.server.say_now("room", "hello");
    eventually("hello is announced", || arrivals(&f).len() == 1).await;
    let chat = f.chat(|chat| chat["unread"] == 1).await;
    let hello = f.messages(&chat).await.remove(0);

    let adapter = Arc::downgrade(f.chats.account(&account).unwrap().adapter.as_ref().unwrap());
    f.chats.set_asleep(true).await;
    assert!(adapter.upgrade().is_none());
    let info = f.ask("chat.accounts", json!({})).await["accounts"][0].clone();
    assert_eq!(info["paused"], false);
    assert_eq!(info["problem"], "");

    // What the user does is kept for later.
    f.server.say_now("room", "are you there?");
    let of = json!({ "account_id": account, "chat_id": chat["id"], "text": "yes" });
    f.ask("chat.send", of).await;
    f.ask(
        "chat.markRead",
        json!({ "account_id": account, "message_id": hello["id"] }),
    )
    .await;
    f.chats.sends_done(Duration::from_millis(300)).await;
    assert_eq!(f.messages(&chat).await.len(), 2);
    // Though it slept meanwhile, it is known that hello was announced.
    let left = News::Settled {
        account: account.clone(),
        chat: chat["id"].as_i64().unwrap(),
        left: Vec::new(),
        until: hello["id"].as_i64().unwrap(),
    };
    eventually("hello is settled", || {
        f.news.lock().unwrap().contains(&left)
    })
    .await;

    f.chats.set_asleep(false).await;
    f.chats.sends_done(Duration::from_secs(5)).await;
    assert!(
        f.server.contents()["room"]
            .iter()
            .any(|(_, text)| text == "yes")
    );
    eventually("the other is announced", || {
        arrivals(&f)
            .iter()
            .any(|(_, text)| text == "are you there?")
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_proxy_makes_accounts_connect_anew() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    f.server.push(Change::Conversation(ConversationPatch {
        capabilities: Some(Capabilities::default()),
        ..ConversationPatch::new("room")
    }));
    f.server.say_now("room", "before");
    f.chat(|chat| chat["unread"] == 1).await;
    let adapter = Arc::downgrade(f.chats.account(&account).unwrap().adapter.as_ref().unwrap());
    let (changes, heard) = tokio::sync::watch::channel(None);
    f.chats.follow_proxy(heard);
    changes.send_replace(Some(crate::proxy::ProxyConfig {
        kind: crate::proxy::ProxyKind::Socks5,
        host: "proxy.example".into(),
        port: 1080,
        username: String::new(),
        password: String::new(),
    }));
    eventually("the old connection is gone", || adapter.upgrade().is_none()).await;
    f.server.say_now("room", "after");
    f.chat(|chat| chat["unread"] == 2).await;
}

/// The service can't forward it, so its words and files are sent anew.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_goes_on_to_another_chat() {
    let f = Fixture::new().await;
    let account = f.sign_in().await;
    for (room, send) in [("room", true), ("other", true), ("news", false)] {
        f.server.push(Change::Conversation(ConversationPatch {
            title: Some(room.into()),
            joined: Some(true),
            capabilities: Some(Capabilities {
                send,
                send_media: send,
                ..Capabilities::default()
            }),
            ..ConversationPatch::new(room)
        }));
    }
    let media = |source: &str| Media {
        kind: MediaKind::Photo,
        source: source.into(),
        name: String::new(),
        mime: "image/png".into(),
        size: 6,
        width: 30,
        height: 20,
        duration_ms: 0,
        spoiler: false,
    };
    let say = |id: &str, position, content| {
        f.server.push(Change::Message(RemoteMessage {
            sender: Some("grace".into()),
            refs: vec![RemoteRef::new("", id)],
            ..RemoteMessage::new("room", position, now_ms(), content)
        }))
    };
    say(
        "1",
        1,
        Content {
            media: vec![media("a tree"), media("a lake")],
            ..Content::text("look")
        },
    );
    say(
        "2",
        2,
        Content {
            protected: true,
            ..Content::text("between us")
        },
    );
    let store = f.chats.store(&account).unwrap();
    let id = |room: &str| {
        let rows = store.conversations(false).unwrap();
        rows.iter().find(|row| row.remote_id == room).map(|r| r.id)
    };
    eventually("all is here", || {
        id("news").is_some()
            && id("room").is_some_and(|id| store.timeline(id, None, 9).unwrap().len() == 2)
    })
    .await;
    let chat = |room| json!({ "account_id": account, "id": id(room) });
    let shown = f.messages(&chat("room")).await;
    let find = |words: &str| shown.iter().find(|message| text(message) == words).unwrap();
    let (look, secret) = (find("look"), find("between us"));
    assert_eq!(look["can_forward"], true);
    assert_eq!(secret["can_forward"], false);
    let forward = |message: &Value, room| json!({ "account_id": account, "message_id": message["id"], "to_account_id": account, "to_chat_id": id(room) });
    f.run("chat.forward", forward(secret, "other"))
        .await
        .unwrap_err();
    f.run("chat.forward", forward(look, "news"))
        .await
        .unwrap_err();
    assert!(f.messages(&chat("news")).await.is_empty());

    f.ask("chat.forward", forward(look, "other")).await;
    let sent = f.messages(&chat("other")).await;
    let mut names = Vec::new();
    for message in &sent {
        // It has nothing to say whose it was.
        assert_eq!(message["forwarded"], false);
        assert_eq!(message["media"][0]["width"], 30);
        let key = message["media"][0]["file"].as_str().unwrap();
        let name = key.strip_prefix(&format!("chats/{account}/")).unwrap();
        let path = f.dir.join("chat").join(&account).join("files").join(name);
        names.push(std::fs::read(path).unwrap());
        assert!(!message["media"][0]["name"].as_str().unwrap().is_empty());
    }
    names.sort();
    assert_eq!(names, [b"a lake".to_vec(), b"a tree".to_vec()]);
    let worded = sent.iter().filter(|m| m["runs"][0]["text"] == "look");
    assert_eq!(worded.count(), 1);
    pause(&f, &account, true).await;
    f.run("chat.forward", forward(look, "other"))
        .await
        .unwrap_err();
}
