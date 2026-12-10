//! Desktop OAuth sign-in. The Go host runs the browser and loopback redirect;
//! these build the authorization URL, exchange the code and fetch the profile
//! photo with the shared `meron_core::oauth` used by mobile.

use base64::Engine as _;
use serde_json::{Value, json};

use meron_core::engine::default_oauth_client;
use meron_core::oauth;
use meron_core::protocol::Request;

pub(crate) async fn dispatch(req: &Request) -> anyhow::Result<Value> {
    let p = req.params.clone();
    let method = req.method.clone();
    tokio::task::spawn_blocking(move || match method.as_str() {
        "oauth.authorizeUrl" => authorize_url(&p),
        "oauth.exchangeCode" => exchange_code(&p),
        "oauth.fetchPhoto" => fetch_photo(&p),
        "oauth.mailbox" => mailbox(&p),
        _ => Err(format!("unknown method: {method}")),
    })
    .await?
    .map_err(anyhow::Error::msg)
}

/// `{provider}` → where its mail is: what `account.connect` takes for it.
fn mailbox(p: &Value) -> Result<Value, String> {
    let provider = str_param(p, "provider");
    let mailbox = oauth::mailbox(&provider).ok_or("unsupported oauth provider")?;
    Ok(json!({
        "auth_type": mailbox.auth_type,
        "host": mailbox.imap_host,
        "port": mailbox.imap_port,
        "tls": true,
        "starttls": false,
        "smtp_host": mailbox.smtp_host,
        "smtp_port": mailbox.smtp_port,
        "smtp_tls": mailbox.smtp_tls,
        "smtp_starttls": !mailbox.smtp_tls,
    }))
}

fn str_param(p: &Value, key: &str) -> String {
    p.get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

fn client(p: &Value) -> Result<oauth::Client, String> {
    match p.get("provider").and_then(Value::as_str).unwrap_or("") {
        provider @ ("gmail"
        | "outlook"
        | oauth::GOOGLE_CALENDAR_PROVIDER
        | oauth::GOOGLE_CONTACTS_PROVIDER
        | oauth::GOOGLE_TASKS_PROVIDER) => Ok(default_oauth_client(provider)),
        _ => Err("unsupported oauth provider".to_string()),
    }
}

/// `{provider, redirect_uri, state, code_challenge, login_hint, scopes}` →
/// `{url}`. `scopes` names the Google services sharing the account's grant.
fn authorize_url(p: &Value) -> Result<Value, String> {
    let also = oauth::service_scopes(p);
    let url = oauth::authorize_url(
        &client(p)?,
        &str_param(p, "redirect_uri"),
        &str_param(p, "state"),
        &str_param(p, "code_challenge"),
        &str_param(p, "login_hint"),
        &also,
    )?;
    Ok(json!({ "url": url }))
}

/// `{provider, code, code_verifier, redirect_uri}` → the tokens and profile.
fn exchange_code(p: &Value) -> Result<Value, String> {
    let client = client(p)?;
    let tokens = oauth::exchange_code(
        &client,
        &str_param(p, "code"),
        &str_param(p, "redirect_uri"),
        &str_param(p, "code_verifier"),
    )?;
    let refresh_token = tokens.refresh_token.clone().unwrap_or_default();
    if refresh_token.is_empty() {
        return Err("OAuth response did not include a refresh token".to_string());
    }
    let profile = oauth::fetch_profile(&client, &tokens)?;
    Ok(json!({
        "email": profile.email,
        "display_name": profile.name,
        "avatar_url": profile.picture,
        "access_token": tokens.access_token,
        "refresh_token": refresh_token,
        "expires_in": tokens.expires_in.unwrap_or(3600),
        "scope": tokens.scope.unwrap_or_default(),
    }))
}

/// `{provider, access_token, refresh_token}` → `{data, ext}`, the base64 photo.
fn fetch_photo(p: &Value) -> Result<Value, String> {
    let photo = oauth::fetch_photo(
        &client(p)?,
        &str_param(p, "access_token"),
        &str_param(p, "refresh_token"),
        "",
    )?;
    Ok(json!({
        "data": base64::engine::general_purpose::STANDARD.encode(photo.bytes),
        "ext": photo.ext,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn call(method: &str, params: Value) -> anyhow::Result<Value> {
        dispatch(&Request {
            id: 1,
            method: method.into(),
            params,
        })
        .await
    }

    #[tokio::test]
    async fn mailbox_answers_what_account_connect_takes() {
        assert_eq!(
            call("oauth.mailbox", json!({"provider": "gmail"}))
                .await
                .unwrap(),
            json!({
                "auth_type": "gmail_oauth",
                "host": "imap.gmail.com",
                "port": 993,
                "tls": true,
                "starttls": false,
                "smtp_host": "smtp.gmail.com",
                "smtp_port": 465,
                "smtp_tls": true,
                "smtp_starttls": false,
            })
        );
        let outlook = call("oauth.mailbox", json!({"provider": "outlook"}))
            .await
            .unwrap();
        assert_eq!(
            (
                &outlook["auth_type"],
                &outlook["host"],
                &outlook["smtp_port"],
                &outlook["smtp_tls"],
                &outlook["smtp_starttls"]
            ),
            (
                &json!("outlook_oauth"),
                &json!("outlook.office365.com"),
                &json!(587),
                &json!(false),
                &json!(true)
            )
        );
        let err = call("oauth.mailbox", json!({"provider": "yahoo"}))
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "unsupported oauth provider");
    }
}
