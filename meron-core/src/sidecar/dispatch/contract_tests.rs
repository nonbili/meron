//! The frontend command contracts in `desktop/testdata/commands/` that the
//! desktop bridge still translates into core methods: each case records what
//! the bridge asks the core (`core_method`, `core_params`) and what the core
//! answers (`core_result`), checked here; `desktop/command_contract_test.go`
//! checks the rest. `UPDATE_COMMAND_FIXTURES=1` records them instead.

use serde_json::Value;

use super::dispatch;
use meron_core::protocol::Request;

include!("../../commands/seed.rs");

/// The commands the bridge translates.
const BRIDGED: &[&str] = &["mail.threadRead"];

fn fixture_path(command: &str) -> String {
    format!(
        "{}/../desktop/testdata/commands/{command}.json",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn updating() -> bool {
    std::env::var("UPDATE_COMMAND_FIXTURES").as_deref() == Ok("1")
}

#[tokio::test]
async fn sidecar_answers_the_recorded_core_calls() {
    for &command in BRIDGED {
        let path = fixture_path(command);
        let text = std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{path}: {err}"));
        let mut fixture: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(fixture["command"], command);
        for case in fixture["cases"].as_array_mut().unwrap() {
            // One the bridge answers without asking the core.
            if case["core_method"].is_null() {
                continue;
            }
            let engine = seeded_engine().await;
            let out = std::sync::Arc::new(tokio::sync::Mutex::new(tokio::io::stdout()));
            let request = Request {
                id: 1,
                method: case["core_method"].as_str().unwrap().into(),
                params: case["core_params"].clone(),
            };
            let got = dispatch(&engine, &request, &out).await.unwrap();
            if updating() {
                case["core_result"] = got;
                continue;
            }
            assert_eq!(
                got,
                case["core_result"],
                "{command} / {}:\n{}",
                case["name"],
                serde_json::to_string_pretty(&got).unwrap()
            );
        }
        if updating() {
            let text = serde_json::to_string_pretty(&fixture).unwrap() + "\n";
            std::fs::write(&path, text).unwrap();
        }
    }
}
