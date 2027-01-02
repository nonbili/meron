use super::*;
use crate::backup::{AccountSecrets, BackupExport, BackupImport, accounts_with_secrets};

/// Mobile `backup.export`. Mirrors the desktop handler in `main.rs`, differing
/// only in where secrets live: the keyed app-private DB rather than an OS
/// keychain.
pub(crate) fn export_mobile_backup(data_dir: &str, params: &Value) -> Result<Value, String> {
    let include_secrets = params
        .get("include_secrets")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let passphrase = opt_str(params, "passphrase");
    let app_version = opt_str(params, "app_version");
    let platform = opt_str(params, "platform");
    let host = crate::backup::Host {
        platform: &platform,
        app_version: &app_version,
    };
    with_mobile_db(data_dir, |conn| {
        let export = || {
            // One snapshot, so the accounts exported are those whose secrets were read.
            let conn = conn.unchecked_transaction()?;
            let secrets = if include_secrets {
                AccountSecrets::read(accounts_with_secrets(&conn)?, &|account| {
                    // One that is no longer JSON reads as none, as on desktop.
                    Ok(store::load_secret(&conn, account)?
                        .and_then(|blob| serde_json::from_str(&blob).ok())
                        .unwrap_or_default())
                })?
            } else {
                AccountSecrets::default()
            };
            let load = |account: &str| secrets.get(account);
            let text =
                crate::backup::export(&conn, include_secrets, Some(&passphrase), host, &load)?;
            anyhow::Ok(BackupExport {
                missing_secret: secrets.missing,
                ..BackupExport::document(text)
            })
        };
        Ok(json!(export().map_err(|err| format!("{err:#}"))?))
    })
}

/// Mobile `backup.import`. An encrypted file opened without a passphrase comes
/// back as `{ "needs_passphrase": true }` rather than an error, so the host can
/// prompt and call again.
pub(crate) fn import_mobile_backup(data_dir: &str, params: &Value) -> Result<Value, String> {
    let text = req_str(params, "backup")?;
    let passphrase = opt_str(params, "passphrase");
    let result = with_mobile_db(data_dir, |conn| {
        let data = match crate::backup::parse(&text, Some(&passphrase)) {
            Ok(data) => data,
            Err(err) if crate::backup::needs_passphrase(&err.to_string()) => {
                return Ok(json!(BackupImport::locked()));
            }
            Err(err) => return Err(format!("{err:#}")),
        };
        let summary = crate::backup::apply(&conn, &data, &|conn, account, secrets| {
            let blob = serde_json::to_string(secrets)?;
            store::upsert_secret(conn, account, &blob)
        })
        .map_err(|err| format!("{err:#}"))?;
        // Restored settings include the app-wide proxy, which socket code reads
        // from a process-global slot rather than the DB.
        crate::proxy::load_global(&conn).map_err(|err| format!("{err:#}"))?;
        Ok(json!(BackupImport::Restored(summary)))
    })?;
    if result.get("needs_passphrase").is_none() {
        crate::ffi::emit_event("calendar.changed", json!({ "method": "backup.import" }));
        crate::ffi::emit_event("tasks.changed", json!({ "method": "backup.import" }));
    }
    Ok(result)
}
