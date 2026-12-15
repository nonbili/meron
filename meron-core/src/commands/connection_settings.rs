//! How an account connects: its proxy (`account.setProxy`), the certificates
//! the user accepted (`account.setCertPin`, after `account.probeCert` showed
//! one), an alias's own SMTP server (`account.setAliasSmtp`), and the
//! servers an address suggests (`account.autodiscover`). A multi-user
//! server's worker refuses them: where it connects is its administrator's
//! choice.

use serde_json::{Value, json};
use std::sync::Arc;

use crate::engine::Engine;
use crate::{proxy, store};

use super::{bool_param, str_param};

pub(super) async fn dispatch(
    engine: &Arc<Engine>,
    command: &str,
    p: &Value,
) -> anyhow::Result<Value> {
    match command {
        "account.setProxy" => set_proxy(engine, p).await,
        "account.setCertPin" => set_cert_pin(engine, p).await,
        "account.probeCert" => probe_cert(p).await,
        "account.setAliasSmtp" => set_alias_smtp(engine, p).await,
        // Network lookups, so on the blocking pool.
        "account.autodiscover" => {
            let params = p.clone();
            tokio::task::spawn_blocking(move || crate::protocol::autodiscover_account(&params))
                .await?
                .map_err(anyhow::Error::msg)
        }
        other => anyhow::bail!("unknown command: {other}"),
    }
}

/// The account a request names, by `id` or `account_id`.
fn account_id(p: &Value) -> &str {
    match str_param(p, "id") {
        "" => str_param(p, "account_id"),
        id => id,
    }
}

/// Point one account at its own proxy, at the app-wide one (anything but an
/// object, or a custom one that names no server), or at a direct connection.
/// Live sessions keep their sockets; the choice applies as they reconnect.
async fn set_proxy(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    let id = account_id(p);
    if id.is_empty() {
        anyhow::bail!("account id required");
    }
    let choice = proxy::ProxyChoice::from_json(
        p.get("proxy")
            .filter(|proxy| proxy.is_object())
            .unwrap_or(&Value::Null),
    );
    store::set_account_proxy(&engine.db.lock().unwrap(), id, &choice)?;
    if let Some(creds) = engine.accounts.lock().await.get_mut(id) {
        creds.proxy = choice;
    }
    Ok(json!({ "ok": true }))
}

/// Pin the certificate the user accepted for a server of an account that
/// exists (by `id`): `cert_pin` for IMAP, `smtp_cert_pin` for submission. A
/// blank or absent one leaves that server's pin as it is.
async fn set_cert_pin(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    // Checked trimmed, kept as given, as the store keys it.
    let id = str_param(p, "id");
    if id.trim().is_empty() {
        anyhow::bail!("account required");
    }
    let given = |key: &str| {
        Some(str_param(p, key).trim())
            .filter(|pin| !pin.is_empty())
            .map(str::to_ascii_lowercase)
    };
    let mut accounts = engine.accounts.lock().await;
    let existing = accounts.get(id);
    let cert_pin = given("cert_pin").or_else(|| existing.and_then(|creds| creds.cert_pin.clone()));
    let smtp_cert_pin =
        given("smtp_cert_pin").or_else(|| existing.and_then(|creds| creds.smtp_cert_pin.clone()));
    store::set_account_cert_pins(
        &engine.db.lock().unwrap(),
        id,
        cert_pin.as_deref(),
        smtp_cert_pin.as_deref(),
    )?;
    if let Some(creds) = accounts.get_mut(id) {
        creds.cert_pin = cert_pin;
        creds.smtp_cert_pin = smtp_cert_pin;
    }
    drop(accounts);
    // Pooled sessions were built with the old trust decision.
    engine.clear_pool(id);
    Ok(json!({ "ok": true }))
}

/// The certificate a server presents, for the user to look at before
/// pinning it: over TLS at once, or after `STARTTLS` (`starttls`) in IMAP or
/// (`protocol` `smtp`) SMTP, through the proxy `proxy` names.
async fn probe_cert(p: &Value) -> anyhow::Result<Value> {
    let host = str_param(p, "host");
    if host.trim().is_empty() {
        anyhow::bail!("server required");
    }
    let port = p
        .get("port")
        .and_then(Value::as_u64)
        .and_then(|port| u16::try_from(port).ok())
        .unwrap_or(0);
    let proxy = proxy::ProxyChoice::from_json(p.get("proxy").unwrap_or(&Value::Null));
    let certificate = crate::tls::probe(
        host,
        port,
        str_param(p, "protocol"),
        bool_param(p, "starttls"),
        proxy.resolve().as_ref(),
    )
    .await?;
    Ok(json!(crate::tls::CertificateProbe { certificate }))
}

/// Give an alias (`email`) its own SMTP server, after signing in to it with
/// `password`, or take it away (a null `smtp`).
async fn set_alias_smtp(engine: &Arc<Engine>, p: &Value) -> anyhow::Result<Value> {
    let id = account_id(p);
    let email = str_param(p, "email");
    if id.is_empty() || email.trim().is_empty() {
        anyhow::bail!("account id and alias email required");
    }
    let smtp = match p.get("smtp") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            serde_json::from_value::<store::AliasSmtp>(value.clone())
                .map_err(|err| anyhow::anyhow!("invalid SMTP server: {err}"))?,
        ),
    };
    crate::engine::set_alias_smtp(engine, id, email, smtp, str_param(p, "password")).await?;
    Ok(json!({ "ok": true }))
}
