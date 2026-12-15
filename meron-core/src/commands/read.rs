//! `mail.threadRead`: the messages of a thread, a single message, or a feed,
//! as the reader shows them.
//!
//! [`read_thread`] and [`read_message`] are also the sidecar's
//! `messages.thread` and `messages.read`.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use std::sync::Arc;

use super::{CommandHost, bool_param, str_param};
use crate::engine::{Engine, canon_folder, read_cached_or_fetch};
use crate::store::{self, LOCAL_ACCOUNT_ID};
use crate::{calendar, openpgp, parse, reply, rss, thread_read};

/// What a thread id names.
pub(super) enum Target {
    /// A feed, or every feed of a feed account: `account#rss#feed`.
    Feed,
    /// A mail thread: `account#folder#t.<base64url thread key>`. The key may
    /// carry a subject branch.
    Thread {
        account: String,
        folder: String,
        key: String,
    },
    /// One message with no thread key: `account#folder#uid`.
    Message {
        account: String,
        folder: String,
        uid: u32,
    },
}

pub(super) fn target(thread_id: &str) -> Option<Target> {
    // Not a feed's after all (a mail folder may be called `rss#`): read on as
    // a mail id, as the desktop bridge did.
    if let Some((account, rest)) = thread_id.split_once("#rss#") {
        let feed = rest.split('#').next().unwrap_or_default();
        if !account.is_empty() && !feed.is_empty() {
            return Some(Target::Feed);
        }
    }
    mail_target(thread_id)
}

/// What `thread_id` names as a mail id, never a feed: for a caller that
/// knows the id is mail, in a folder that may be called `rss`.
pub(super) fn mail_target(thread_id: &str) -> Option<Target> {
    let first = thread_id.find('#')?;
    let last = thread_id.rfind('#')?;
    if first == 0 || last <= first {
        return None;
    }
    let account = thread_id[..first].to_string();
    let folder = thread_id[first + 1..last].to_string();
    let key = &thread_id[last + 1..];
    if let Some(encoded) = key.strip_prefix("t.") {
        let key = String::from_utf8(URL_SAFE_NO_PAD.decode(encoded).ok()?).ok()?;
        return Some(Target::Thread {
            account,
            folder,
            key,
        });
    }
    let uid = key.parse::<u32>().ok()?;
    Some(Target::Message {
        account,
        folder,
        uid,
    })
}

/// A page of a thread, as the frontend asks for it: `thread_id`, `limit`
/// (none: the whole thread, as marking it read scans it), `before_cursor` and
/// `for_print`. An id that names nothing reads as an empty thread.
pub(super) async fn read(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    params: &Value,
) -> anyhow::Result<Value> {
    let thread_id = str_param(params, "thread_id");
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .map(|n| n as u32);
    let before_cursor = Some(str_param(params, "before_cursor")).filter(|c| !c.is_empty());
    let for_print = bool_param(params, "for_print");
    match target(thread_id) {
        Some(Target::Feed) => {
            let cursor = before_cursor.and_then(rss_cursor);
            let (messages, next_cursor) =
                rss::read_thread_page(&engine.db.lock().unwrap(), thread_id, cursor, limit)?;
            Ok(thread_read::ThreadPage {
                messages,
                next_cursor,
            }
            .to_json())
        }
        Some(Target::Thread {
            account,
            folder,
            key,
        }) => {
            read_thread(
                engine,
                host,
                ThreadRequest {
                    account: &account,
                    folder: &folder,
                    thread_id,
                    key: &key,
                    limit,
                    before_cursor,
                    for_print,
                },
            )
            .await
        }
        Some(Target::Message {
            account,
            folder,
            uid,
        }) => {
            let detail = read_message(engine, &account, &folder, uid).await?;
            Ok(single_message(&account, thread_id, &folder, &detail))
        }
        None => Ok(json!({ "messages": [] })),
    }
}

/// Decode a feed page cursor, `ts:<seconds>:<item key>`.
fn rss_cursor(raw: &str) -> Option<(i64, String)> {
    let (ts, key) = raw.strip_prefix("ts:")?.split_once(':')?;
    Some((ts.parse().ok()?, key.to_string()))
}

/// A page of a thread to read.
pub struct ThreadRequest<'a> {
    pub account: &'a str,
    /// As the thread id spells it.
    pub folder: &'a str,
    /// The id the frontend knows the thread by, which its messages carry.
    pub thread_id: &'a str,
    /// The thread key, with any subject branch.
    pub key: &'a str,
    /// None: the whole thread, as marking it read scans it.
    pub limit: Option<u32>,
    pub before_cursor: Option<&'a str>,
    pub for_print: bool,
}

/// A page of a thread, from local folders or a mail account's store.
pub async fn read_thread(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    request: ThreadRequest<'_>,
) -> anyhow::Result<Value> {
    let (key, subject_filter) = store::split_thread_key(request.key);
    let page = ThreadPage {
        thread_id: request.thread_id,
        key: &key,
        subject_filter: subject_filter.as_deref(),
        limit: request.limit,
        before_cursor: request.before_cursor,
        for_print: request.for_print,
    };
    if request.account == LOCAL_ACCOUNT_ID {
        local_thread(engine, request.folder, page).await
    } else {
        thread(engine, host, request.account, request.folder, page).await
    }
}

/// One message as the reader shows it, from local folders or a mail
/// account's store: see [`message_detail`].
pub async fn read_message(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    uid: u32,
) -> anyhow::Result<Value> {
    if account == LOCAL_ACCOUNT_ID {
        local_message(engine, folder, uid).await
    } else {
        message_detail(engine, account, &canon_folder(folder), uid).await
    }
}

struct ThreadPage<'a> {
    thread_id: &'a str,
    /// The root thread key, any branch split off into `subject_filter`.
    key: &'a str,
    subject_filter: Option<&'a str>,
    limit: Option<u32>,
    before_cursor: Option<&'a str>,
    for_print: bool,
}

async fn thread(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    account: &str,
    folder: &str,
    page: ThreadPage<'_>,
) -> anyhow::Result<Value> {
    let folder = canon_folder(folder);
    // A page for the reader (not a full scan) also brings in referenced
    // messages missing from the store, so it shows the whole conversation.
    if page.limit.is_some() {
        host.fill_thread_gaps(account, page.key);
    }
    thread_read::read_thread_page(
        engine,
        thread_read::ThreadReadArgs {
            account,
            folder: &folder,
            thread_id: page.thread_id,
            thread_key: page.key,
            subject_filter: page.subject_filter,
            limit: page.limit,
            for_print: page.for_print,
            before_cursor: page.before_cursor,
            media_root: engine.host.media_root(),
        },
        Some(host.thread_bodies_fetched(account)),
    )
    .await
}

/// A thread in local folders: its attachment files back on disk first.
async fn local_thread(
    engine: &Arc<Engine>,
    folder: &str,
    page: ThreadPage<'_>,
) -> anyhow::Result<Value> {
    let archive = engine.host.local_archive(engine)?;
    let folder = store::canon_local_folder(folder);
    let media_root = parse::media_root();
    {
        // Only the page being read: an old conversation may be long.
        let db = archive.db.lock().unwrap();
        let (headers, _) = thread_read::thread_page_headers(
            &db,
            LOCAL_ACCOUNT_ID,
            &folder,
            page.key,
            page.subject_filter,
            page.limit,
            page.before_cursor,
        )?;
        let messages = headers
            .into_iter()
            .map(|header| {
                let folder = if header.folder.is_empty() {
                    folder.clone()
                } else {
                    header.folder
                };
                (folder, header.uid)
            })
            .collect::<Vec<_>>();
        store::restore_local_media(&db, &messages, &media_root)?;
    }
    sync_local_identity(engine, &archive);
    thread_read::read_thread_page(
        &archive,
        thread_read::ThreadReadArgs {
            account: LOCAL_ACCOUNT_ID,
            folder: &folder,
            thread_id: page.thread_id,
            thread_key: page.key,
            subject_filter: page.subject_filter,
            limit: page.limit,
            for_print: page.for_print,
            before_cursor: page.before_cursor,
            media_root,
        },
        None,
    )
    .await
}

/// A message in local folders: its attachment files back on disk first.
async fn local_message(engine: &Arc<Engine>, folder: &str, uid: u32) -> anyhow::Result<Value> {
    let archive = engine.host.local_archive(engine)?;
    store::restore_local_media(
        &archive.db.lock().unwrap(),
        &[(store::canon_local_folder(folder), uid)],
        &parse::media_root(),
    )?;
    sync_local_identity(engine, &archive);
    message_detail(&archive, LOCAL_ACCOUNT_ID, &canon_folder(folder), uid).await
}

/// Local folders answer with the user's addresses as the main store has them,
/// so their mail reads as sent by them.
fn sync_local_identity(main: &Arc<Engine>, archive: &Arc<Engine>) {
    let result = store::sync_local_identity(&main.db.lock().unwrap(), &archive.db.lock().unwrap());
    if let Err(err) = result {
        eprintln!("meron-core: local identity sync failed: {err:#}");
    }
}

/// One message as the reader shows it, downloaded if it isn't stored yet:
/// `message` (the parsed message), and what the thread read also ships with
/// each message: `outgoing`, `reply`, `invite` and `crypto`.
async fn message_detail(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    uid: u32,
) -> anyhow::Result<Value> {
    let mut message = read_cached_or_fetch(engine, account, folder, uid).await?;
    let (mine, ours, others, in_sent) = {
        let db = engine.db.lock().unwrap();
        (
            store::self_addrs(&db, account),
            store::all_self_addrs(&db),
            store::other_self_addrs(&db, account),
            store::in_sent_mailbox(&db, account, folder),
        )
    };
    // Shaped like the thread read's, without the calendar text.
    let invite = message
        .invite
        .take()
        .or_else(|| calendar::invite_from_attachments(&parse::media_root(), &message.attachments))
        .map(|invite| {
            calendar::invite_json_for(&engine.db.lock().unwrap(), account, &invite, &mine)
        });
    let outgoing = in_sent
        || store::account_message_is_outgoing(
            account,
            &mine,
            folder,
            &message.from_addr,
            message.delivered,
        );
    // The same reply rule the thread read ships with every message, so a
    // single-message read seeds a reply identically.
    let reply = reply::message_reply(
        &reply::ReplyTarget {
            from_name: &message.from_name,
            from_addr: &message.from_addr,
            reply_to: &message.reply_to,
            to: &message.to,
            cc: &message.cc,
            in_sent,
            delivered: Some(message.delivered),
        },
        &reply::OwnAddrs {
            account: &mine,
            all: &ours,
            others: &others,
        },
    );
    // The OpenPGP state as the thread read ships it (trust from the current
    // keys): without it a decrypted message would look plain, and a reply to it
    // wouldn't be guarded as one to encrypted mail.
    let crypto = message
        .crypto
        .as_ref()
        .filter(|c| !c.is_empty())
        .map(|status| {
            openpgp::mime::view_json(
                status,
                &openpgp::keyring::current(),
                account,
                &message.from_addr,
                outgoing,
            )
        });
    Ok(json!({
        "outgoing": outgoing,
        "reply": reply,
        "invite": invite,
        "crypto": crypto,
        "message": serde_json::to_value(message)?
    }))
}

/// A single message as the reader's one-message thread, the way the desktop
/// bridge shaped it: the folder as the thread id spells it, and empty
/// optional fields left out.
fn single_message(account: &str, thread_id: &str, folder: &str, detail: &Value) -> Value {
    let message = &detail["message"];
    let text = |key: &str| message[key].as_str().unwrap_or_default().to_string();
    let mut out = json!({
        "id": thread_id,
        "account_id": account,
        "folder_id": folder,
        "thread_id": thread_id,
        "from_name": text("from_name"),
        "from_addr": text("from_addr"),
        "to": text("to"),
        "subject": text("subject"),
        "preview": text("preview"),
        "body": text("body"),
        "date": message["date"].as_i64().unwrap_or_default(),
        "unread": false,
        "starred": false,
    });
    let fields = out.as_object_mut().expect("an object");
    if detail["outgoing"].as_bool() == Some(true) {
        fields.insert("outgoing".into(), Value::Bool(true));
    }
    for key in [
        "reply_to",
        "cc",
        "bcc",
        "message_id",
        "references",
        "body_html",
    ] {
        let value = text(key);
        if !value.is_empty() {
            fields.insert(key.into(), Value::String(value));
        }
    }
    let attachments = message["attachments"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    fields.insert(
        "has_attachments".into(),
        Value::Bool(!attachments.is_empty()),
    );
    if !attachments.is_empty() {
        fields.insert("attachments".into(), Value::Array(attachments));
    }
    for key in ["reply", "invite", "crypto"] {
        if !detail[key].is_null() {
            fields.insert(key.into(), detail[key].clone());
        }
    }
    json!({ "messages": [out] })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_ids_name_what_the_bridge_read() {
        assert!(matches!(target("rss-news#rss#feed-1"), Some(Target::Feed)));
        assert!(matches!(
            target("rss-news#rss#feed-1#x"),
            Some(Target::Feed)
        ));
        assert!(target("#rss#feed-1").is_none());
        assert!(target("rss-news#rss#").is_none());
        // Mail in a folder called `rss#`.
        match target("acc#rss##42") {
            Some(Target::Message {
                account,
                folder,
                uid,
            }) => {
                assert_eq!(
                    (account.as_str(), folder.as_str(), uid),
                    ("acc", "rss#", 42)
                )
            }
            _ => panic!("not a message"),
        }
        let key = URL_SAFE_NO_PAD.encode("<root@example.com>");
        match target(&format!("ada@example.com#Projects/Garden#t.{key}")) {
            Some(Target::Thread {
                account,
                folder,
                key,
            }) => assert_eq!(
                (account.as_str(), folder.as_str(), key.as_str()),
                ("ada@example.com", "Projects/Garden", "<root@example.com>")
            ),
            _ => panic!("not a thread"),
        }
        assert!(matches!(
            target("ada@example.com#INBOX#42"),
            Some(Target::Message { uid: 42, .. })
        ));
        for nothing in [
            "",
            "nonsense",
            "#INBOX#1",
            "ada#INBOX",
            "ada#INBOX#t.!!",
            "ada#INBOX#x",
        ] {
            assert!(target(nothing).is_none(), "{nothing}");
        }
    }

    /// The single-message read keeps what the reader needs (its OpenPGP
    /// state, reply recipients, being sent by the user) and leaves out empty
    /// optional fields, as the desktop bridge did.
    #[test]
    fn a_single_message_reads_as_a_one_message_thread() {
        let detail = json!({
            "outgoing": true,
            "reply": { "to": "Ann <ann@example.com>" },
            "invite": null,
            "crypto": { "encrypted": true, "trust": "known" },
            "message": {
                "from_name": "Ann",
                "from_addr": "ann@example.com",
                "subject": "Hello",
                "body": "hi there",
                "cc": "",
                "message_id": "<m1@example.com>",
                "date": 42,
                "attachments": [],
            },
        });
        let got = single_message("acc", "acc#inbox#7", "inbox", &detail);
        assert_eq!(
            got,
            json!({ "messages": [{
                "id": "acc#inbox#7",
                "account_id": "acc",
                "folder_id": "inbox",
                "thread_id": "acc#inbox#7",
                "outgoing": true,
                "from_name": "Ann",
                "from_addr": "ann@example.com",
                "to": "",
                "message_id": "<m1@example.com>",
                "subject": "Hello",
                "preview": "",
                "body": "hi there",
                "date": 42,
                "unread": false,
                "starred": false,
                "has_attachments": false,
                "reply": { "to": "Ann <ann@example.com>" },
                "crypto": { "encrypted": true, "trust": "known" },
            }] })
        );
    }

    /// A subject branch rides inside the encoded key, as thread cards mint it.
    #[test]
    fn a_branch_stays_in_the_thread_key() {
        let key = URL_SAFE_NO_PAD.encode("k1#Todo");
        match target(&format!("acc#INBOX#t.{key}")) {
            Some(Target::Thread { key, .. }) => {
                assert_eq!(key, "k1#Todo");
                assert_eq!(
                    store::split_thread_key(&key),
                    ("k1".to_string(), Some("Todo".to_string()))
                );
            }
            _ => panic!("not a thread"),
        }
    }
}
