//! How an account connects: its proxy (`account.setProxy`), the certificates
//! the user accepted (`account.setCertPin`, after `account.probeCert` showed
//! one), an alias's own SMTP server (`account.setAliasSmtp`), and the
//! servers an address suggests (`account.autodiscover`). A multi-user
//! server's worker refuses them, where it connects being its administrator's
//! choice; but where users' mailboxes may be on servers of theirs, it shows
//! a certificate and autodiscovers, reaching servers as its guard allows.

use serde_json::{Value, json};
use std::sync::Arc;

use crate::engine::Engine;
use crate::{proxy, store};

use super::{
    AccountAutodiscoverParams, AccountProbeCertParams, AccountSetAliasSmtpParams,
    AccountSetCertPinParams, AccountSetProxyParams, parse,
};

pub(super) async fn dispatch(
    engine: &Arc<Engine>,
    command: &str,
    p: &Value,
) -> anyhow::Result<Value> {
    match command {
        "account.setProxy" => set_proxy(engine, parse(command, p)?).await,
        "account.setCertPin" => set_cert_pin(engine, parse(command, p)?).await,
        "account.probeCert" => probe_cert(parse(command, p)?).await,
        "account.setAliasSmtp" => set_alias_smtp(engine, parse(command, p)?).await,
        // Network lookups, so on the blocking pool.
        "account.autodiscover" => {
            let p: AccountAutodiscoverParams = parse(command, p)?;
            let params = json!({ "email": p.email });
            tokio::task::spawn_blocking(move || crate::protocol::autodiscover_account(&params))
                .await?
                .map_err(anyhow::Error::msg)
        }
        other => anyhow::bail!("unknown command: {other}"),
    }
}

/// The account a request names, by `id` or `account_id`.
fn account_id<'a>(id: &'a str, account_id: &'a str) -> &'a str {
    if id.is_empty() { account_id } else { id }
}

/// Point one account at its own proxy, at the app-wide one (anything but an
/// object, or a custom one that names no server), or at a direct connection.
/// Live sessions keep their sockets; the choice applies as they reconnect.
async fn set_proxy(engine: &Arc<Engine>, p: AccountSetProxyParams) -> anyhow::Result<Value> {
    let id = account_id(&p.id, &p.account_id);
    if id.is_empty() {
        anyhow::bail!("account id required");
    }
    let choice = proxy::ProxyChoice::from_json(if p.proxy.is_object() {
        &p.proxy
    } else {
        &Value::Null
    });
    store::set_account_proxy(&engine.db.lock().unwrap(), id, &choice)?;
    if let Some(creds) = engine.accounts.lock().await.get_mut(id) {
        creds.proxy = choice;
    }
    Ok(json!({ "ok": true }))
}

/// Pin the certificate the user accepted for a server of an account that
/// exists (by `id`): `cert_pin` for IMAP, `smtp_cert_pin` for submission. A
/// blank or absent one leaves that server's pin as it is.
async fn set_cert_pin(engine: &Arc<Engine>, p: AccountSetCertPinParams) -> anyhow::Result<Value> {
    // Checked trimmed, kept as given, as the store keys it.
    let id = p.id.as_str();
    if id.trim().is_empty() {
        anyhow::bail!("account required");
    }
    let given = |pin: &str| {
        Some(pin.trim())
            .filter(|pin| !pin.is_empty())
            .map(str::to_ascii_lowercase)
    };
    let mut accounts = engine.accounts.lock().await;
    let existing = accounts.get(id);
    let cert_pin = given(&p.cert_pin).or_else(|| existing.and_then(|creds| creds.cert_pin.clone()));
    let smtp_cert_pin =
        given(&p.smtp_cert_pin).or_else(|| existing.and_then(|creds| creds.smtp_cert_pin.clone()));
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
async fn probe_cert(p: AccountProbeCertParams) -> anyhow::Result<Value> {
    if p.host.trim().is_empty() {
        anyhow::bail!("server required");
    }
    let proxy = proxy::ProxyChoice::from_json(&p.proxy);
    let certificate = crate::tls::probe(
        &p.host,
        p.port.unwrap_or(0),
        &p.protocol,
        p.starttls,
        proxy.resolve().as_ref(),
    )
    .await?;
    Ok(json!(crate::tls::CertificateProbe { certificate }))
}

/// Give an alias (`email`) its own SMTP server, after signing in to it with
/// `password`, or take it away (a null `smtp`).
async fn set_alias_smtp(
    engine: &Arc<Engine>,
    p: AccountSetAliasSmtpParams,
) -> anyhow::Result<Value> {
    let id = account_id(&p.id, &p.account_id);
    if id.is_empty() || p.email.trim().is_empty() {
        anyhow::bail!("account id and alias email required");
    }
    crate::engine::set_alias_smtp(engine, id, &p.email, p.smtp, &p.password).await?;
    Ok(json!({ "ok": true }))
}
