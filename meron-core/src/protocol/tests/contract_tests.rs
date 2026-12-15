//! Mobile's answers to the frontend commands that move onto the shared
//! command layer, pinned in `fixtures/<command>.json`: each case runs
//! through `dispatch_mobile_protocol_request` against the commands' seed
//! store, kept in a data folder, and records what mobile answers (`result`,
//! or `error`) and what it left in the store (`state`). Mobile keeps its own
//! checks, error texts and answer shapes, which its Kotlin models decode.
//!
//! Grace's server is out of reach, so a write to it fails as `offline`,
//! unless a case says `"server": true`: then she is served by [`FakeImap`],
//! which takes every command and holds no mail, so writes succeed and find
//! no copies, and [`FakeSmtp`], which takes every message. She has a password stored unless a case says
//! `"secret": false`. `UPDATE_COMMAND_FIXTURES=1` records the answers
//! instead.

use serde_json::Value;

use crate::protocol::{Request, dispatch_mobile_protocol_request};
use crate::test_support::TempDir;

include!("../../commands/seed.rs");

/// The commands pinned, with what their cases need seeded.
const MARKS: &[&str] = &["mail.markRead", "mail.markStarred"];
const PLACEMENTS: &[&str] = &["mail.move", "mail.copy", "mail.archive", "mail.delete"];
const TAGS: &[&str] = &["mail.setTags", "mail.tagList", "mail.replaceTag"];
const RULES: &[&str] = &[
    "mail.rules",
    "mail.setRules",
    "mail.ruleMatches",
    "mail.runRule",
    "mail.ruleStatus",
    "mail.stopRule",
];
const INVITES: &[&str] = &["invite.respond"];
const SOURCES: &[&str] = &["mail.messageSource"];
const COMPOSE: &[&str] = &["mail.send", "mail.saveDraft", "mail.discardDraft"];
const READS: &[&str] = &[
    "mail.threadRead",
    "mail.contactThreads",
    "mail.starredItems",
];
const FOLDERS: &[&str] = &[
    "mail.folderCreate",
    "mail.folderDelete",
    "mail.folderRename",
    "mail.folderSetNotify",
    "mail.markAllRead",
    "mail.emptyFolder",
];

fn fixture_path(command: &str) -> String {
    format!(
        "{}/src/protocol/tests/fixtures/{command}.json",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn updating() -> bool {
    std::env::var("UPDATE_COMMAND_FIXTURES").as_deref() == Ok("1")
}

/// A mobile error as the fixtures record it: `offline` for a refused
/// connection, however the platform words it. Mobile errors are text, so
/// the OS error number (which no language changes) is matched too:
/// ECONNREFUSED on Linux, macOS and Windows, and EPERM or EACCES where a
/// sandbox refuses the connection.
fn mobile_error(message: &str) -> String {
    if offline_text(message) {
        return "offline".into();
    }
    message.to_string()
}

/// Run `command`'s cases, or record them.
fn check(command: &str) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let path = fixture_path(command);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{path}: {err}"));
    let mut fixture: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(fixture["command"], command);
    for case in fixture["cases"].as_array_mut().unwrap() {
        let dir = TempDir::new("mobile-contract");
        let engine = runtime.block_on(seeded_engine_in(&dir));
        prepare_mutations(&engine);
        let placing = PLACEMENTS.contains(&command);
        let filing = FOLDERS.contains(&command);
        if placing || filing {
            seed_folders(&engine);
        }
        let ruling = RULES.contains(&command);
        let tagging = TAGS.contains(&command);
        if tagging {
            seed_tags(&engine);
        }
        // Rules alone for the rule commands: a run's tags must be its own.
        if tagging || ruling {
            seed_rules(&engine);
        }
        let inviting = INVITES.contains(&command);
        if inviting {
            seed_invite(&engine);
        }
        // A run queued and waiting, with no worker to take it: what the
        // status reports and a stop takes away.
        if ["mail.ruleStatus", "mail.stopRule"].contains(&command) {
            crate::store::queue_existing_rule(&engine.db.lock().unwrap(), "r-greenhouse").unwrap();
        }
        if case["server"] == Value::Bool(true) {
            let port = FakeImap::port();
            engine
                .db
                .lock()
                .unwrap()
                .execute(
                    "UPDATE accounts SET config = json_set(config, '$.port', ?1, '$.tls', json('false'),
                            '$.smtp_port', ?2, '$.smtp_tls', json('false'),
                            '$.smtp_starttls', json('false'))
                      WHERE id = 'grace@example.org'",
                    [port, FakeSmtp::port()],
                )
                .unwrap();
        }
        if case["secret"] != Value::Bool(false) {
            // As mobile keeps it: `Secrets` as JSON, in the store.
            let secret = r#"{"password":"fixture-password"}"#;
            crate::store::upsert_secret(&engine.db.lock().unwrap(), "grace@example.org", secret)
                .unwrap();
        }
        // The ids this case minted, in the order its answer and state name them.
        let mut minted = Vec::new();
        let request = Request {
            id: 1,
            method: command.into(),
            params: case["params"].clone(),
        };
        let (got, error) = match dispatch_mobile_protocol_request(&request, dir.to_str().unwrap()) {
            Ok(mut got) => {
                stable(&mut got);
                // Files kept under the data folder, wherever this run made it.
                let text = got.to_string().replace(dir.to_str().unwrap(), "$DATA");
                let mut got: Value = serde_json::from_str(&text).unwrap();
                made_now(&mut got, &mut minted);
                // A message's size, which its Date header (written as the
                // day falls) and MIME boundaries vary: there or not.
                for key in ["sent_bytes", "saved_bytes"] {
                    if let Some(size) = got.get_mut(key).filter(|size| size.as_u64() > Some(0)) {
                        *size = "some".into();
                    }
                }
                (got, Value::Null)
            }
            Err(message) => (Value::Null, Value::String(mobile_error(&message))),
        };
        let state = if inviting {
            invite_state(&engine)
        } else if filing {
            folders_state(&engine)
        } else if placing || COMPOSE.contains(&command) {
            mail_state(&engine)
        } else if command == "mail.runRule" {
            // A run hands its server writes to a background worker, which
            // changes the flags and the run log in its own time: only what
            // the run wrote before answering is pinned.
            tags_state(&engine)
        } else if ruling {
            serde_json::json!({
                "tags": tags_state(&engine),
                "flags": flag_state(&engine),
                "status": crate::store::rule_status(&engine.db.lock().unwrap()).unwrap(),
            })
        } else if tagging {
            tags_state(&engine)
        } else {
            flag_state(&engine)
        };
        let mut state = state;
        made_now(&mut state, &mut minted);
        if updating() {
            let case = case.as_object_mut().unwrap();
            for (key, value) in [("result", got), ("error", error), ("state", state)] {
                if value.is_null() {
                    case.remove(key);
                } else {
                    case.insert(key.into(), value);
                }
            }
            continue;
        }
        let name = &case["name"];
        assert_eq!(got, case["result"], "{command} / {name}:\n{got:#}");
        assert_eq!(error, case["error"], "{command} / {name}");
        assert_eq!(state, case["state"], "{command} / {name}:\n{state:#}");
    }
    if updating() {
        let text = serde_json::to_string_pretty(&fixture).unwrap() + "\n";
        std::fs::write(&path, text).unwrap();
    }
}

#[test]
fn mobile_marks_answer_as_pinned() {
    for &command in MARKS {
        check(command);
    }
}

#[test]
fn mobile_tags_answer_as_pinned() {
    for &command in TAGS {
        check(command);
    }
}

#[test]
fn mobile_folder_commands_answer_as_pinned() {
    for &command in FOLDERS {
        check(command);
    }
}

#[test]
fn mobile_reads_answer_as_pinned() {
    for &command in READS {
        check(command);
    }
}

#[test]
fn mobile_rules_answer_as_pinned() {
    for &command in RULES {
        check(command);
    }
}

#[test]
fn mobile_message_source_answers_as_pinned() {
    for &command in SOURCES {
        check(command);
    }
}

#[test]
fn mobile_invites_answer_as_pinned() {
    for &command in INVITES {
        check(command);
    }
}

#[test]
fn mobile_compose_answers_as_pinned() {
    for &command in COMPOSE {
        check(command);
    }
}

#[test]
fn mobile_placements_answer_as_pinned() {
    for &command in PLACEMENTS {
        check(command);
    }
}

/// Grace's mail, as `account folder uid subject`: where a placement left
/// it. (Mobile has no local folders to look in.)
fn mail_state(engine: &crate::engine::Engine) -> Value {
    let db = engine.db.lock().unwrap();
    let mut stmt = db
        .prepare(
            "SELECT account || ' ' || folder || ' ' || uid || ' ' || subject
               FROM messages WHERE account = 'grace@example.org' ORDER BY folder, uid",
        )
        .unwrap();
    let rows: Vec<String> = stmt
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    serde_json::json!(rows)
}

/// What a run made up as it went, as the fixtures record it: an id minted
/// for a rule saved without one (a v4 UUID; any other stays as it is) as `uuid-<n>`, numbered as
/// `minted` first met it, so the answer and the store must agree on it; and
/// a log entry's time (`at`, within a minute of now) as `now`.
fn made_now(value: &mut Value, minted: &mut Vec<String>) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    fn walk(value: &mut Value, key: &str, now: i64, minted: &mut Vec<String>) {
        match value {
            Value::Object(fields) => {
                for (key, value) in fields {
                    walk(value, key, now, minted);
                }
            }
            Value::Array(items) => {
                for item in items {
                    walk(item, key, now, minted);
                }
            }
            Value::String(text)
                if text.len() == 36
                    && uuid::Uuid::parse_str(text).is_ok_and(|id| id.get_version_num() == 4) =>
            {
                let n = match minted.iter().position(|id| id == text) {
                    Some(n) => n,
                    None => {
                        minted.push(text.clone());
                        minted.len() - 1
                    }
                };
                *text = format!("uuid-{}", n + 1);
            }
            Value::Number(number)
                if key == "at" && number.as_i64().is_some_and(|at| (at - now).abs() <= 60) =>
            {
                *value = "now".into();
            }
            _ => {}
        }
    }
    walk(value, "", now, minted);
}

/// Ada's invitation to Grace, in the Greenhouse plans message (INBOX 10).
fn seed_invite(engine: &crate::engine::Engine) {
    let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Fixture//EN\r\nMETHOD:REQUEST\r\n\
               BEGIN:VEVENT\r\nUID:greenhouse-build@example.com\r\nSEQUENCE:0\r\n\
               DTSTAMP:20260101T090000Z\r\nDTSTART:20270110T100000Z\r\n\
               DTEND:20270110T120000Z\r\nSUMMARY:Build the greenhouse\r\n\
               LOCATION:Allotment 4\r\nORGANIZER;CN=Ada Example:mailto:ada@example.com\r\n\
               ATTENDEE;CN=Grace;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:grace@example.org\r\n\
               END:VEVENT\r\nEND:VCALENDAR\r\n";
    let invite = crate::calendar::parse_invite(ics).expect("the fixture invitation parses");
    engine
        .db
        .lock()
        .unwrap()
        .execute(
            "UPDATE messages SET json = json_set(json, '$.invite', json(?1))
              WHERE account = 'grace@example.org' AND folder = 'INBOX' AND uid = 10",
            [serde_json::to_string(&invite).unwrap()],
        )
        .unwrap();
}

/// How Grace answered invitations, and the calendar's events from mail.
fn invite_state(engine: &crate::engine::Engine) -> Value {
    let db = engine.db.lock().unwrap();
    let rows = |sql: &str| -> Vec<String> {
        let mut stmt = db.prepare(sql).unwrap();
        stmt.query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    serde_json::json!({
        "responses": rows(
            "SELECT account || ' ' || uid || ' ' || recurrence_id || ' ' || response || ' ' || sequence
               FROM invite_responses ORDER BY 1",
        ),
        "events": rows(
            "SELECT account || ' ' || title || ' ' || invite_uid || ' ' || response || ' '
                    || thread_id || ' ' || message_id || ' ' || start_at
               FROM events WHERE invite_uid != '' ORDER BY 1",
        ),
    })
}

/// Every mail account's folders, as `account name special_use notify`, its
/// mail, as `account folder uid msg_id seen`, and the feed account's folders
/// and which feed is filed in which: what a folder command changed.
fn folders_state(engine: &crate::engine::Engine) -> Value {
    let db = engine.db.lock().unwrap();
    let rows = |sql: &str| -> Vec<String> {
        let mut stmt = db.prepare(sql).unwrap();
        stmt.query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    serde_json::json!({
        "folders": rows(
            "SELECT account || ' ' || name || ' ' || coalesce(special_use, '-') || ' ' || notify
               FROM folders ORDER BY account, name",
        ),
        "mail": rows(
            "SELECT account || ' ' || folder || ' ' || uid || ' ' || msg_id || ' ' || seen
               FROM messages ORDER BY account, folder, uid, msg_id",
        ),
        "feed_folders": crate::rss::folders(&db, "rss-news")
            .unwrap()
            .iter()
            .map(|folder| folder["id"].clone())
            .collect::<Vec<_>>(),
        "feeds": rows("SELECT id || ' ' || folder FROM subscriptions ORDER BY id"),
    })
}

/// The tags in mobile's store, as `account tag_key tag`, and its rules'
/// tags: where a tag change reached. (Mobile has no local folders.)
fn tags_state(engine: &crate::engine::Engine) -> Value {
    let db = engine.db.lock().unwrap();
    let mut stmt = db
        .prepare(
            "SELECT account || ' ' || tag_key || ' ' || tag FROM message_tags
              WHERE state IN (0, 1) ORDER BY 1",
        )
        .unwrap();
    let tags: Vec<String> = stmt
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let rules: Vec<Value> = crate::store::rules_for_editing(&db)
        .unwrap()
        .into_iter()
        .map(|rule| serde_json::json!([rule.id, rule.tags]))
        .collect();
    serde_json::json!({ "tags": tags, "rules": rules })
}

/// An IMAP server on this machine that takes every command and holds no
/// mail: folders select empty-handed, searches and fetches find nothing, and
/// every change is accepted. Its folders are Grace's: INBOX, Archive, Trash,
/// Junk and Sent. It keeps nothing between commands, so one serves every
/// case.
struct FakeImap;

impl FakeImap {
    /// The port it serves on, started on first use.
    fn port() -> u16 {
        static PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
        *PORT.get_or_init(Self::start)
    }

    /// Serve on a free port, for as long as the tests run; the port.
    fn start() -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for socket in listener.incoming().flatten() {
                std::thread::spawn(move || Self::serve(socket));
            }
        });
        port
    }

    fn serve(socket: std::net::TcpStream) {
        use std::io::{BufRead, BufReader, Read, Write};
        let mut writer = socket.try_clone().unwrap();
        let mut reader = BufReader::new(socket);
        let send = |writer: &mut std::net::TcpStream, text: &str| {
            writer.write_all(text.as_bytes()).is_ok()
        };
        if !send(
            &mut writer,
            "* OK [CAPABILITY IMAP4rev1 MOVE UIDPLUS ID] fake ready\r\n",
        ) {
            return;
        }
        let mut line = String::new();
        loop {
            line.clear();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            // A literal follows its line: take it (and the rest of the
            // command) before answering.
            let mut command = line.trim_end().to_string();
            while let Some(size) = literal_size(&command) {
                if !command.ends_with("+}") && !send(&mut writer, "+ go on\r\n") {
                    return;
                }
                let mut literal = vec![0; size];
                if reader.read_exact(&mut literal).is_err() {
                    return;
                }
                let mut rest = String::new();
                if reader.read_line(&mut rest).unwrap_or(0) == 0 {
                    return;
                }
                command = rest.trim_end().to_string();
            }
            let line = line.trim_end();
            let (tag, rest) = line.split_once(' ').unwrap_or((line, ""));
            let verb = rest.split(' ').next().unwrap_or("").to_ascii_uppercase();
            let sub = rest.split(' ').nth(1).unwrap_or("").to_ascii_uppercase();
            let untagged = match (verb.as_str(), sub.as_str()) {
                ("CAPABILITY", _) => "* CAPABILITY IMAP4rev1 MOVE UIDPLUS ID\r\n".to_string(),
                ("AUTHENTICATE", _) => {
                    if !send(&mut writer, "+ \r\n") {
                        return;
                    }
                    let mut answer = String::new();
                    if reader.read_line(&mut answer).unwrap_or(0) == 0 {
                        return;
                    }
                    String::new()
                }
                ("SELECT" | "EXAMINE", _) => {
                    "* 0 EXISTS\r\n* OK [UIDVALIDITY 7] ok\r\n* OK [UIDNEXT 40] ok\r\n".into()
                }
                ("STATUS", _) => {
                    let folder = rest.split(' ').nth(1).unwrap_or("INBOX");
                    format!("* STATUS {folder} (MESSAGES 0 UIDNEXT 40 UIDVALIDITY 7 UNSEEN 0)\r\n")
                }
                ("LIST" | "LSUB", _) => concat!(
                    "* LIST () \"/\" INBOX\r\n",
                    "* LIST (\\Archive) \"/\" Archive\r\n",
                    "* LIST (\\Trash) \"/\" Trash\r\n",
                    "* LIST (\\Junk) \"/\" Junk\r\n",
                    "* LIST (\\Sent) \"/\" Sent\r\n",
                    "* LIST (\\Drafts) \"/\" Drafts\r\n",
                )
                .into(),
                ("SEARCH", _) | ("UID", "SEARCH") => "* SEARCH\r\n".into(),
                // The one message it holds, for the message source: UID 77,
                // unread, which no other fixture names.
                ("UID", "FETCH")
                    if rest.split(' ').nth(2) == Some("77") && rest.contains("BODY.PEEK[]") =>
                {
                    format!(
                        "* 1 FETCH (UID 77 FLAGS () BODY[] {{{}}}\r\n{SOURCE_MESSAGE})\r\n",
                        SOURCE_MESSAGE.len()
                    )
                }
                ("ID", _) => "* ID NIL\r\n".into(),
                ("LOGOUT", _) => "* BYE fake leaving\r\n".into(),
                _ => String::new(),
            };
            if !send(&mut writer, &format!("{untagged}{tag} OK done\r\n")) || verb == "LOGOUT" {
                return;
            }
        }
    }
}

/// An SMTP server on this machine that signs anyone in and takes every
/// message, keeping none.
struct FakeSmtp;

impl FakeSmtp {
    /// The port it serves on, started on first use.
    fn port() -> u16 {
        static PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
        *PORT.get_or_init(|| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            std::thread::spawn(move || {
                for socket in listener.incoming().flatten() {
                    std::thread::spawn(move || Self::serve(socket));
                }
            });
            port
        })
    }

    fn serve(socket: std::net::TcpStream) {
        use std::io::{BufRead, BufReader, Write};
        let mut writer = socket.try_clone().unwrap();
        let mut reader = BufReader::new(socket);
        if writer.write_all(b"220 fake ready\r\n").is_err() {
            return;
        }
        let mut line = String::new();
        loop {
            line.clear();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            let verb = line
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_uppercase();
            let answer: &[u8] = match verb.as_str() {
                "EHLO" => b"250-fake\r\n250 AUTH PLAIN LOGIN\r\n",
                "AUTH" => b"235 welcome\r\n",
                "DATA" => {
                    if writer.write_all(b"354 go on\r\n").is_err() {
                        return;
                    }
                    // The message, to its lone dot.
                    loop {
                        line.clear();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 {
                            return;
                        }
                        if line.trim_end_matches(['\r', '\n']) == "." {
                            break;
                        }
                    }
                    b"250 taken\r\n"
                }
                "QUIT" => {
                    let _ = writer.write_all(b"221 bye\r\n");
                    return;
                }
                _ => b"250 ok\r\n",
            };
            if writer.write_all(answer).is_err() {
                return;
            }
        }
    }
}

/// The message [`FakeImap`] holds, as its server keeps it.
const SOURCE_MESSAGE: &str = "From: Ada Example <ada@example.com>\r\n\
To: Grace Sample <grace@example.org>\r\n\
Subject: Seed list\r\n\
Date: Thu, 1 Jan 2026 09:00:00 +0000\r\n\
Message-ID: <m77@example.com>\r\n\
MIME-Version: 1.0\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Tomatoes, beans and marigolds.\r\n";

/// The size of the literal a command line ends with (`{12}` or `{12+}`).
fn literal_size(line: &str) -> Option<usize> {
    let open = line.rfind('{')?;
    let size = line[open + 1..].strip_suffix('}')?;
    size.strip_suffix('+').unwrap_or(size).parse().ok()
}
