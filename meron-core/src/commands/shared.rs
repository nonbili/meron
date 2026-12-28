//! What a member may do to a mailbox someone else shares with them. Every
//! command says so in the manifest, and all of them are checked here, before
//! any runs; what deletes mail for good is checked again where it does
//! (`Engine::refuse_deleting_for_good`).

use serde_json::Value;

use super::manifest::{self, Members};
use crate::engine::Engine;

const OWNER_ONLY: &str = "Only the owner of this shared mailbox can do that";

/// Refuses `command` if it is not for a member to run on a mailbox `params`
/// name.
pub(super) fn check(engine: &Engine, command: &str, params: &Value) -> anyhow::Result<()> {
    if engine.shared.values().all(|shared| !shared.member) {
        return Ok(());
    }
    let members = manifest::command(command).map_or(Members::Refused, |entry| entry.members);
    if members == Members::Allowed {
        return Ok(());
    }
    let named = accounts(params);
    // One that names no account could be about any.
    anyhow::ensure!(!named.is_empty(), OWNER_ONLY);
    for account in named {
        let Some(shared) = engine.shared.get(account) else {
            continue;
        };
        let allowed = match members {
            Members::Deleting => shared.deletes_for_good(),
            _ => !shared.member,
        };
        anyhow::ensure!(allowed, OWNER_ONLY);
    }
    Ok(())
}

/// Every account `params` name, themselves or in the id of a thread.
fn accounts(params: &Value) -> Vec<&str> {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
    };
    ["account_id", "id", "account", "target_account_id"]
        .into_iter()
        .filter_map(text)
        .chain(
            ["thread_id", "message_id"]
                .into_iter()
                .filter_map(text)
                .filter_map(|id| id.split_once('#').map(|(account, _)| account)),
        )
        .collect()
}
