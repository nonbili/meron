//! Mobile's answers to the frontend commands that move onto the shared
//! command layer, pinned in `fixtures/<command>.json`: each case runs
//! through `dispatch_mobile_protocol_request` against the commands' seed
//! store, kept in a data folder, and records what mobile answers (`result`,
//! or `error`) and what it left in the store (`state`). Mobile keeps its own
//! checks, error texts and answer shapes, which its Kotlin models decode.
//!
//! Grace's server is out of reach, so a write to it fails as `offline`. She
//! has a password stored unless a case says `"secret": false`.
//! `UPDATE_COMMAND_FIXTURES=1` records the answers instead.

use serde_json::Value;

use crate::protocol::{Request, dispatch_mobile_protocol_request};
use crate::test_support::TempDir;

include!("../../commands/seed.rs");

/// The commands pinned, with what their cases need seeded.
const MARKS: &[&str] = &["mail.markRead", "mail.markStarred"];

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
    let closed = [
        "Connection refused",
        "actively refused",
        "Operation not permitted",
        "Permission denied",
    ];
    let codes = [111, 61, 10061, 1, 13];
    if closed.iter().any(|closed| message.contains(closed))
        || codes
            .iter()
            .any(|code| message.contains(&format!("(os error {code})")))
    {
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
        if case["secret"] != Value::Bool(false) {
            // As mobile keeps it: `Secrets` as JSON, in the store.
            let secret = r#"{"password":"fixture-password"}"#;
            crate::store::upsert_secret(&engine.db.lock().unwrap(), "grace@example.org", secret)
                .unwrap();
        }
        let request = Request {
            id: 1,
            method: command.into(),
            params: case["params"].clone(),
        };
        let (got, error) = match dispatch_mobile_protocol_request(&request, dir.to_str().unwrap()) {
            Ok(mut got) => {
                stable(&mut got);
                (got, Value::Null)
            }
            Err(message) => (Value::Null, Value::String(mobile_error(&message))),
        };
        let state = flag_state(&engine);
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
