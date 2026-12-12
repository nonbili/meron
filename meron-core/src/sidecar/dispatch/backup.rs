use serde_json::{Value, json};
use std::sync::Arc;

use meron_core::engine::Engine;
use meron_core::protocol::Request;
use meron_core::{backup, proxy, secrets, store};

use crate::Writer;
use crate::sidecar::params::*;

/// Write `data` to a new file only its owner can read: a backup may hold
/// account passwords (encrypted) and contacts.
fn write_private(path: &str, data: &[u8]) -> anyhow::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}

/// Handle `backup.*`: export and import of the whole store.
pub(crate) async fn dispatch(
    engine: &Arc<Engine>,
    req: &Request,
    _out: &Writer,
) -> anyhow::Result<Value> {
    let p = &req.params;
    match req.method.as_str() {
        // Serialize accounts, prefs, feeds and settings to a backup document
        // (see `backup`). The passphrase-based key derivation is deliberately
        // slow, so this runs on the blocking pool rather than the reactor.
        "backup.export" => {
            let include_secrets = p
                .get("include_secrets")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let passphrase = p
                .get("passphrase")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            // The Go host owns the product version; core only knows its crate's.
            // The platform goes with it because desktop and mobile version
            // independently, so the number alone doesn't identify a build.
            let app_version = p
                .get("app_version")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let platform = p
                .get("platform")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let engine = engine.clone();
            let text = tokio::task::spawn_blocking(move || {
                // Secrets are read up front, with the DB lock released, because
                // they come from the OS keychain — the slowest and most
                // failure-prone dependency here (a Flatpak Secret portal with no
                // backend can hang outright). Holding the store lock across that
                // would stall every other request behind a backup.
                let secrets: std::collections::HashMap<String, secrets::Secrets> =
                    if include_secrets {
                        let ids = {
                            let conn = engine.db.lock().unwrap();
                            store::list_accounts(&conn)?
                                .iter()
                                .filter_map(|account| account.get("id").and_then(Value::as_str))
                                .map(str::to_string)
                                .collect::<Vec<_>>()
                        };
                        ids.into_iter()
                            // An account whose entry is missing or unreadable exports
                            // without one rather than failing the whole backup.
                            .map(|id| {
                                let loaded = secrets::load(&id).unwrap_or_default();
                                (id, loaded)
                            })
                            .collect()
                    } else {
                        std::collections::HashMap::new()
                    };
                backup::export(
                    &engine.db.lock().unwrap(),
                    include_secrets,
                    Some(passphrase.as_str()),
                    backup::Host {
                        platform: platform.as_str(),
                        app_version: app_version.as_str(),
                    },
                    &|account| secrets.get(account).cloned().unwrap_or_default(),
                )
            })
            .await??;
            // A large backup (photos in the Local address book) can outgrow
            // what the host reads as one reply line, so the host may name a
            // file for the document instead.
            match p.get("file").and_then(Value::as_str) {
                Some(file) => {
                    write_private(file, text.as_bytes())?;
                    Ok(json!(backup::BackupExport {
                        backup: None,
                        file: Some(file.into())
                    }))
                }
                None => Ok(json!(backup::BackupExport::document(text))),
            }
        }

        // Restore a backup document. An encrypted file opened without a
        // passphrase comes back as `needs_passphrase` (not an error) so the UI
        // can prompt and call again instead of showing a failure.
        "backup.import" => {
            let text = req_str(p, "backup")?;
            let passphrase = p
                .get("passphrase")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let engine = engine.clone();
            let outcome = tokio::task::spawn_blocking(move || {
                let data = match backup::parse(&text, Some(passphrase.as_str())) {
                    Ok(data) => data,
                    Err(err) if backup::needs_passphrase(&err.to_string()) => return Ok(None),
                    Err(err) => return Err(err),
                };
                let conn = engine.db.lock().unwrap();
                let summary = backup::apply(&conn, &data, &|conn, account, secret| {
                    // Mirror DesktopHost::store_secret: the keychain owns the
                    // secret, and the legacy SQLite column stays empty.
                    secrets::store(account, secret)?;
                    if !secret.password.is_empty() {
                        meron_core::sync::mark_secret_change(conn, account, false)?;
                    }
                    Ok(())
                })?;
                // Restored settings include the app-wide proxy, which socket
                // code reads from a process-global slot.
                proxy::load_global(&conn)?;
                Ok(Some(summary))
            })
            .await??;
            match outcome {
                Some(summary) => Ok(json!(backup::BackupImport::Restored(summary))),
                None => Ok(json!(backup::BackupImport::locked())),
            }
        }

        other => Err(anyhow::anyhow!("unknown method: {other}")),
    }
}
