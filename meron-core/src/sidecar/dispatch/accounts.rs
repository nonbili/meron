use serde_json::{Value, json};
use std::sync::Arc;

use meron_core::engine::Engine;
use meron_core::engine::*;
use meron_core::protocol::Request;
use meron_core::{imap, parse, proxy, secrets, store};

use crate::sidecar::idle::*;
use crate::sidecar::params::*;
use crate::{Writer, emit};

/// Handle `account.*`: connecting and per-account settings (listing is a
/// shared frontend command, [`meron_core::commands`]).
pub(crate) async fn dispatch(
    engine: &Arc<Engine>,
    req: &Request,
    out: &Writer,
) -> anyhow::Result<Value> {
    let p = &req.params;
    match req.method.as_str() {
        // Store (and validate) IMAP credentials for an account.
        "account.connect" => {
            let id = req_str(p, "account").or_else(|_| req_str(p, "id"))?;
            let host = req_str(p, "host")?;
            let mut creds = imap::Creds {
                host: host.clone(),
                port: req_u16(p, "port").unwrap_or(993),
                user: req_str(p, "user")?,
                password: p
                    .get("password")
                    .and_then(Value::as_str)
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
                tls: p.get("tls").and_then(Value::as_bool).unwrap_or(true),
                starttls: p.get("starttls").and_then(Value::as_bool).unwrap_or(false),
                smtp_host: req_str(p, "smtp_host").unwrap_or(host),
                smtp_port: req_u16(p, "smtp_port").unwrap_or(587),
                smtp_tls: p.get("smtp_tls").and_then(Value::as_bool).unwrap_or(true),
                smtp_starttls: p
                    .get("smtp_starttls")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                auth_type: p
                    .get("auth_type")
                    .and_then(Value::as_str)
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "password".to_string()),
                access_token: p
                    .get("access_token")
                    .and_then(Value::as_str)
                    .map(|s| s.to_string()),
                refresh_token: p
                    .get("refresh_token")
                    .and_then(Value::as_str)
                    .map(|s| s.to_string()),
                token_expires_at: p
                    .get("token_expires_at")
                    .and_then(Value::as_i64)
                    .unwrap_or(0),
                oauth_client_id: p
                    .get("oauth_client_id")
                    .or_else(|| p.get("client_id"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                oauth_client_secret: p
                    .get("oauth_client_secret")
                    .or_else(|| p.get("client_secret"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                oauth_token_url: p
                    .get("oauth_token_url")
                    .or_else(|| p.get("token_url"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                oauth_scope: p
                    .get("oauth_scope")
                    .or_else(|| p.get("scope"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                proxy: proxy::ProxyChoice::from_json(p.get("proxy").unwrap_or(&Value::Null)),
                // Set once the user has inspected and accepted a certificate
                // that webpki rejects (see `account.probeCert`).
                cert_pin: cert_pin_param(p, "cert_pin"),
                smtp_cert_pin: cert_pin_param(p, "smtp_cert_pin"),
                rejected_grant: None,
            };
            // A reconnect resends the setup form, which has no field for the
            // account's proxy or the certificates it accepted. Carry those over
            // from the stored account so saving credentials again does not
            // silently reset them.
            let omitted = imap::OmittedSettings {
                proxy: p.get("proxy").is_none(),
                cert_pin: p.get("cert_pin").is_none(),
                smtp_cert_pin: p.get("smtp_cert_pin").is_none(),
                password: p.get("password").is_none(),
            };
            if omitted.any() {
                let stored = {
                    let db = engine.db.lock().unwrap();
                    store::load_account(&db, &id)?
                };
                if let Some(mut stored) = stored {
                    // The password lives in the keychain, not the account row,
                    // so the stored creds have to be hydrated before they can
                    // supply one.
                    if omitted.password {
                        let db = engine.db.lock().unwrap();
                        engine.host.apply_secret(&db, &id, &mut stored);
                    }
                    creds.carry_over(&stored, omitted);
                }
            }
            // Password accounts validate before storage. OAuth accounts may be
            // created directly after Google's token exchange; IMAP validation
            // can be slow or network-dependent, and later sync/watch calls will
            // surface any mailbox access failure.
            // The check may shorten the username to the part before the @, so
            // the address that stands in for a missing email is read first.
            let login = creds.user.clone();
            if p.get("validate").and_then(Value::as_bool).unwrap_or(true) {
                imap::check_new_account(&mut creds).await?;
            }
            let meta = store::AccountMeta {
                engine: "mail".to_string(),
                provider: p
                    .get("provider")
                    .and_then(Value::as_str)
                    .unwrap_or("custom")
                    .to_string(),
                email: p
                    .get("email")
                    .and_then(Value::as_str)
                    .unwrap_or(&login)
                    .to_string(),
                display_name: p
                    .get("display_name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                avatar_url: p
                    .get("avatar_url")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                sender_name: p
                    .get("sender_name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            };
            {
                let db = engine.db.lock().unwrap();
                store::upsert_account(&db, &id, &meta, &creds)?;
            }
            secrets::store(&id, &secrets::Secrets::from_creds(&creds))?;
            if !creds.is_oauth() && !creds.password.is_empty() {
                meron_core::sync::mark_secret_change(&engine.db.lock().unwrap(), &id, false)?;
            }
            engine.accounts.lock().await.insert(id.clone(), creds);
            // This call also edits an existing account (server settings, a new
            // password, a reconnect). Replacing the cached creds is not enough:
            // warm pooled sessions and the live IDLE watcher are already
            // authenticated against the *old* server, and would keep serving
            // reads and pushes from it indefinitely. Drop the pool and wake the
            // watchers so the next connection is made with what was just saved.
            engine.clear_pool(&id);
            engine.resume_signal.notify_waiters();
            // Start watching the new account right away. Only startup resumed
            // IDLE for known accounts, so an account added mid-session stayed
            // unwatched (and its INBOX unwarmed) until the next launch: mail
            // arrived on the server and nothing pushed it into the store.
            if !engine.is_paused(&id) {
                if start_idle_watch(engine.clone(), out.clone(), id.clone(), "INBOX".to_string()) {
                    spawn_body_prefetch(engine.clone(), id.clone(), "INBOX".to_string());
                }
                start_notify_folder_watches(engine, out, &id);
            }
            Ok(json!({ "ok": true, "account": id }))
        }

        // Fetch the certificate a mail server presents, so the account dialog
        // can show it and let the user pin it. Needed for local bridges (Proton
        // Mail Bridge) whose self-signed leaf webpki refuses outright; nothing
        // is sent over the probe connection.
        "account.probeCert" => {
            let host = req_str(p, "host")?;
            let port = req_u16(p, "port").unwrap_or(993);
            let protocol = p
                .get("protocol")
                .and_then(Value::as_str)
                .unwrap_or("imap")
                .to_string();
            let starttls = p.get("starttls").and_then(Value::as_bool).unwrap_or(false);
            let proxy = proxy::ProxyChoice::from_json(p.get("proxy").unwrap_or(&Value::Null));
            let info =
                meron_core::tls::probe(&host, port, &protocol, starttls, proxy.resolve().as_ref())
                    .await?;
            Ok(json!(meron_core::tls::CertificateProbe {
                certificate: info
            }))
        }

        // Forget an account: drop its in-memory creds, cached state, and the
        // keychain secret. The IDLE watcher notices the account is gone on its
        // next loop and exits.
        "account.remove" => {
            let id = req_str(p, "account").or_else(|_| req_str(p, "id"))?;
            engine.accounts.lock().await.remove(&id);
            // Drop any warm sessions: their creds are gone and must not be reused.
            engine.clear_pool(&id);
            let was_local = {
                let db = engine.db.lock().unwrap();
                let was_local = store::account_engine(&db, &id)?.as_deref() == Some("local");
                for key in store::alias_smtp_secret_keys(&db, &id) {
                    let _ = engine.host.delete_secret(&db, &key);
                }
                store::delete_account(&db, &id)?;
                was_local
            };
            parse::remove_account_media(&parse::media_root(), &id);
            if secrets::delete(&id).is_ok() && !was_local {
                meron_core::sync::mark_secret_change(&engine.db.lock().unwrap(), &id, true)?;
            }
            emit(out, "scheduled.changed", json!({})).await;
            Ok(json!({ "ok": true }))
        }

        // Set the account's display name.
        // Point one account at a different proxy than the app-wide setting (or
        // at none). Live sessions keep their sockets; the choice applies as
        // they reconnect.
        "account.setProxy" => {
            let id = req_str(p, "account").or_else(|_| req_str(p, "id"))?;
            let choice = proxy::ProxyChoice::from_json(p.get("proxy").unwrap_or(&Value::Null));
            store::set_account_proxy(&engine.db.lock().unwrap(), &id, &choice)?;
            if let Some(creds) = engine.accounts.lock().await.get_mut(&id) {
                creds.proxy = choice;
            }
            Ok(json!({ "ok": true }))
        }

        // Store certificate pins the user accepted for an account that already
        // exists — a server whose certificate rotated, or one whose failure only
        // showed up on a later sync or send. Omitting a key leaves that server's
        // pin alone; an explicit null clears it.
        "account.setCertPin" => {
            let id = req_str(p, "account").or_else(|_| req_str(p, "id"))?;
            let mut accounts = engine.accounts.lock().await;
            let existing = accounts.get(&id);
            let cert_pin = match p.get("cert_pin") {
                Some(_) => cert_pin_param(p, "cert_pin"),
                None => existing.and_then(|creds| creds.cert_pin.clone()),
            };
            let smtp_cert_pin = match p.get("smtp_cert_pin") {
                Some(_) => cert_pin_param(p, "smtp_cert_pin"),
                None => existing.and_then(|creds| creds.smtp_cert_pin.clone()),
            };
            store::set_account_cert_pins(
                &engine.db.lock().unwrap(),
                &id,
                cert_pin.as_deref(),
                smtp_cert_pin.as_deref(),
            )?;
            if let Some(creds) = accounts.get_mut(&id) {
                creds.cert_pin = cert_pin;
                creds.smtp_cert_pin = smtp_cert_pin;
            }
            drop(accounts);
            // Pooled sessions were built with the old trust decision.
            engine.clear_pool(&id);
            Ok(json!({ "ok": true }))
        }

        // Set or clear the account's UI avatar URL/path.
        "account.setAvatar" => {
            let id = req_str(p, "account").or_else(|_| req_str(p, "id"))?;
            let avatar_url = req_str(p, "avatar_url").unwrap_or_default();
            {
                let db = engine.db.lock().unwrap();
                db.execute(
                    "UPDATE accounts SET avatar_url = ?1, updated_at = strftime('%s', 'now') WHERE id = ?2",
                    rusqlite::params![avatar_url.trim(), id],
                )?;
            }
            Ok(json!({ "ok": true }))
        }

        // Give an alias its own SMTP server (after signing in to it with the
        // password given) or take it away (a null `smtp`). The only way an
        // alias's server changes: see `store::Alias::smtp`.
        "account.setAliasSmtp" => {
            let id = req_str(p, "account").or_else(|_| req_str(p, "id"))?;
            let email = req_str(p, "email")?;
            let smtp = match p.get("smtp") {
                None | Some(Value::Null) => None,
                Some(value) => Some(
                    serde_json::from_value::<store::AliasSmtp>(value.clone())
                        .map_err(|err| anyhow::anyhow!("invalid SMTP server: {err}"))?,
                ),
            };
            let password = req_str(p, "password").unwrap_or_default();
            set_alias_smtp(engine, &id, &email, smtp, &password).await?;
            Ok(json!({ "ok": true }))
        }

        // Pause/resume automatic checking. Pausing stops the IDLE watcher and
        // gates background syncs; resuming restarts the watcher for mail accounts.
        "account.setPaused" => {
            let id = req_str(p, "account").or_else(|_| req_str(p, "id"))?;
            let enabled = req_bool(p, "enabled")?;
            store::set_account_pref(&engine.db.lock().unwrap(), &id, "paused", enabled)?;
            if enabled {
                // Wake live watchers so the just-paused one shuts down promptly,
                // and drop warm sessions so a paused account holds no connections.
                engine.pause_signal.notify_waiters();
                engine.clear_pool(&id);
            } else if !is_rss(engine, &id)? {
                // Resume: restart the IDLE watcher (deduped) and warm the inbox.
                if start_idle_watch(engine.clone(), out.clone(), id.clone(), "INBOX".to_string()) {
                    spawn_body_prefetch(engine.clone(), id.clone(), "INBOX".to_string());
                }
                start_notify_folder_watches(engine, out, &id);
            }
            Ok(json!({ "ok": true }))
        }

        other => Err(anyhow::anyhow!("unknown method: {other}")),
    }
}
