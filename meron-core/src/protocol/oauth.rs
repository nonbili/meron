use super::*;

use crate::oauth;

pub(crate) fn add_mobile_oauth_account(data_dir: &str, params: &Value) -> Result<Value, String> {
    let email = req_str(params, "email")?;
    if !email.contains('@') {
        return Err("invalid email".to_string());
    }
    let provider = req_str(params, "provider")?.to_lowercase();
    let mailbox =
        oauth::mailbox(&provider).ok_or_else(|| "unsupported oauth provider".to_string())?;
    let username = opt_str(params, "username");
    let access_token = opt_str(params, "access_token");
    // `refresh_token` is optional: platform-managed accounts (e.g. Android
    // Gmail via AccountManager) have no refresh token because the OS re-mints
    // short-lived access tokens and pushes them in via `account.updateOAuthToken`.
    let refresh_token = opt_str(params, "refresh_token");
    let oauth_client_id = opt_str(params, "client_id");
    let oauth_client_secret = opt_str(params, "client_secret");
    let oauth_token_url = opt_str(params, "token_url");
    let oauth_scope = opt_str(params, "scope");
    let imap_host = params
        .get("imap_host")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(mailbox.imap_host)
        .to_string();
    let smtp_host = params
        .get("smtp_host")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(mailbox.smtp_host)
        .to_string();
    let imap_port = req_u16(params, "imap_port").unwrap_or(mailbox.imap_port);
    let smtp_port = req_u16(params, "smtp_port").unwrap_or(mailbox.smtp_port);
    // The provider's own security goes with its own port. A caller choosing
    // another port gets the mode that port implies (465 TLS, 587 STARTTLS),
    // unless it names one with `smtp_tls`/`smtp_starttls`.
    let (smtp_tls, smtp_starttls) = if smtp_port == mailbox.smtp_port
        && params.get("smtp_tls").is_none()
        && params.get("smtp_starttls").is_none()
    {
        (mailbox.smtp_tls, !mailbox.smtp_tls)
    } else {
        explicit_or_inferred_tls_mode(params, "smtp_tls", "smtp_starttls", None, true, smtp_port)
    };
    let token_expires_at = params
        .get("token_expires_at")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let creds = Creds {
        host: imap_host,
        port: imap_port,
        user: if username.is_empty() {
            email.clone()
        } else {
            username
        },
        password: String::new(),
        tls: true,
        starttls: false,
        smtp_host,
        smtp_port,
        smtp_tls,
        smtp_starttls,
        auth_type: mailbox.auth_type.to_string(),
        access_token: if access_token.is_empty() {
            None
        } else {
            Some(access_token)
        },
        refresh_token: if refresh_token.is_empty() {
            None
        } else {
            Some(refresh_token)
        },
        token_expires_at,
        oauth_client_id,
        oauth_client_secret,
        oauth_token_url,
        oauth_scope,
        proxy: crate::proxy::ProxyChoice::from_json(params.get("proxy").unwrap_or(&Value::Null)),
        cert_pin: None,
        smtp_cert_pin: None,
        rejected_grant: None,
    };
    let id = account_id(&email);
    let meta = AccountMeta {
        engine: "mail".to_string(),
        provider,
        email: email.clone(),
        display_name: opt_str(params, "display_name"),
        // An avatar already set, possibly chosen by the user, outlives a
        // reconnect: an empty one here keeps it.
        avatar_url: if stored_avatar_url(data_dir, &id).is_empty() {
            opt_str(params, "avatar_url")
        } else {
            String::new()
        },
        sender_name: opt_str(params, "sender_name"),
    };

    let result = with_mobile_db(data_dir, |conn| {
        store::upsert_account(&conn, &id, &meta, &creds).map_err(|err| err.to_string())?;
        store_mobile_secret(&conn, &id, &creds)?;
        let mut account = store::list_accounts(&conn)
            .map_err(|err| err.to_string())?
            .into_iter()
            .find(|account| account.get("id").and_then(Value::as_str) == Some(id.as_str()))
            .ok_or_else(|| "account not found after save".to_string())?;
        if let Some(obj) = account.as_object_mut() {
            obj.insert(
                "needs_reconnect".to_string(),
                json!(account_needs_reconnect(&creds)),
            );
        }
        Ok(json!({ "account": account }))
    })?;
    crate::ffi::evict_engine_account(&id);
    Ok(result)
}

/// Refresh the stored access token for a platform-managed OAuth account.
///
/// Used by Android Gmail (AccountManager), where the OS — not `meron-core` —
/// holds the long-lived credential and mints short-lived access tokens. The
/// platform calls this right before a sync to push the freshly minted token.
pub(crate) fn update_mobile_oauth_token(data_dir: &str, params: &Value) -> Result<Value, String> {
    let id = req_account_id(params)?;
    let access_token = req_str(params, "access_token")?;
    if access_token.trim().is_empty() {
        return Err("access_token is required".to_string());
    }
    let token_expires_at = params
        .get("token_expires_at")
        .and_then(Value::as_i64)
        .unwrap_or_else(|| now_epoch_seconds() + 3600);

    let result = with_mobile_db(data_dir, |conn| {
        let mut creds = load_mobile_account_creds(&conn, &id)?;
        if !creds.is_oauth() {
            return Err(format!("account is not oauth: {id}"));
        }
        creds.access_token = Some(access_token.clone());
        // This command is used by platform-managed OAuth hosts such as Android
        // AccountManager. Once the host owns refresh, any old browser-flow
        // refresh token must not be reused by core.
        creds.refresh_token = None;
        creds.token_expires_at = token_expires_at;
        creds.rejected_grant = None;
        store::save_account_config(&conn, &id, &creds).map_err(|err| err.to_string())?;
        store_mobile_secret(&conn, &id, &creds)?;
        let mut account = store::list_accounts(&conn)
            .map_err(|err| err.to_string())?
            .into_iter()
            .find(|account| account.get("id").and_then(Value::as_str) == Some(id.as_str()))
            .ok_or_else(|| "account not found after update".to_string())?;
        if let Some(obj) = account.as_object_mut() {
            obj.insert(
                "needs_reconnect".to_string(),
                json!(account_needs_reconnect(&creds)),
            );
        }
        Ok(json!({ "ok": true, "account": account }))
    })?;
    crate::ffi::evict_engine_account(&id);
    Ok(result)
}

/// `{provider, client_id, redirect_uri, state, code_challenge, login_hint,
/// scopes}` → `{url}`, the authorization URL the host opens. `scopes` names
/// the Google services sharing the account's grant, for a Calendar, Contacts
/// or Tasks sign-in (as the `needs_sign_in` answer listed them).
pub(crate) fn mobile_oauth_authorize_url(params: &Value) -> Result<Value, String> {
    let provider = req_str(params, "provider")?.to_lowercase();
    let client = oauth::Client {
        client_id: mobile_client_id(&provider, params)?,
        provider,
        ..oauth::Client::default()
    };
    let url = oauth::authorize_url(
        &client,
        &req_str(params, "redirect_uri")?,
        &req_str(params, "state")?,
        &req_str(params, "code_challenge")?,
        &opt_str(params, "login_hint"),
        &oauth::service_scopes(params),
    )?;
    Ok(json!({ "url": url }))
}

/// `oauth.configure`: the app's own Google clients, as the mobile build bakes
/// them in (the Microsoft one is the core's, the same for every app). Google grants shared by Calendar, Contacts and Tasks refresh with
/// these, as desktop's do with its own; mail accounts keep their client on
/// the account and do not need them.
pub(crate) fn configure_mobile_oauth(params: &Value) -> Result<Value, String> {
    crate::engine::set_oauth_defaults(crate::engine::OAuthDefaults {
        google_client_id: opt_str(params, "google_client_id").trim().to_string(),
        google_client_secret: opt_str(params, "google_client_secret").trim().to_string(),
        google_token_url: opt_str(params, "google_token_url").trim().to_string(),
    });
    Ok(json!({ "ok": true }))
}

/// `oauth.exchangeCode` for a Google service sign-in (Calendar, Contacts,
/// Tasks): `{provider, code, code_verifier, redirect_uri}` → the tokens and
/// the address they are for, which the host hands straight to the service's
/// `*.addGoogle`/`googleTasks.add`. Nothing is stored here: the service keeps
/// the grant only once it has connected. The client is the one
/// `oauth.configure` set, so the grant later refreshes with the client that
/// was granted it.
pub(crate) fn exchange_mobile_service_code(params: &Value) -> Result<Value, String> {
    let provider = req_str(params, "provider")?.to_lowercase();
    if !oauth::is_google_service(&provider) {
        return Err("unsupported oauth provider".to_string());
    }
    let client = crate::engine::default_oauth_client(&provider);
    if client.client_id.trim().is_empty() {
        return Err("Google sign-in is not configured".to_string());
    }
    let tokens = oauth::exchange_code(
        &client,
        &req_str(params, "code")?,
        &opt_str(params, "redirect_uri"),
        &opt_str(params, "code_verifier"),
    )?;
    let refresh_token = tokens.refresh_token.clone().unwrap_or_default();
    if refresh_token.trim().is_empty() {
        return Err("OAuth response did not include a refresh token".to_string());
    }
    let profile = oauth::fetch_profile(&client, &tokens)?;
    Ok(json!({
        "email": profile.email,
        "display_name": profile.name,
        "access_token": tokens.access_token,
        "refresh_token": refresh_token,
        "expires_in": tokens.expires_in.unwrap_or(3600),
        "scope": tokens.scope.unwrap_or_default(),
    }))
}

/// The client a mobile sign-in uses: the Google one the app names, or the
/// core's Microsoft one, which every app shares.
fn mobile_client_id(provider: &str, params: &Value) -> Result<String, String> {
    if provider == "outlook" {
        return Ok(crate::engine::default_oauth_client("outlook").client_id);
    }
    req_str(params, "client_id")
}

pub(crate) fn exchange_mobile_oauth_code(data_dir: &str, params: &Value) -> Result<Value, String> {
    let requested_email = opt_str(params, "email");
    let provider = req_str(params, "provider")?.to_lowercase();
    if provider != "gmail" && provider != "outlook" {
        return Err("unsupported oauth provider".to_string());
    }
    let code = req_str(params, "code")?;
    let client = oauth::Client {
        provider: provider.clone(),
        client_id: mobile_client_id(&provider, params)?,
        client_secret: opt_str(params, "client_secret"),
        token_url: opt_str(params, "token_url"),
        userinfo_url: opt_str(params, "userinfo_url"),
        photo_url: opt_str(params, "photo_url"),
    };

    let token = oauth::exchange_code(
        &client,
        &code,
        &opt_str(params, "redirect_uri"),
        &opt_str(params, "code_verifier"),
    )?;
    let refresh_token = token
        .refresh_token
        .clone()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| Some(opt_str(params, "refresh_token")).filter(|value| !value.is_empty()))
        .ok_or_else(|| "oauth response missing refresh_token".to_string())?;
    let token_expires_at = now_epoch_seconds() + token.expires_in.unwrap_or(3600);
    let (claim_email, claim_name) =
        oauth::parse_id_token_claims(token.id_token.as_deref().unwrap_or(""));
    // A Gmail reconnect must learn who signed in: from the id token, or
    // else from the profile.
    let profile_missing = requested_email.is_empty()
        || !claim_email.contains('@')
        || opt_str(params, "display_name").is_empty()
        || opt_str(params, "sender_name").is_empty()
        || opt_str(params, "avatar_url").is_empty();
    let profile = if provider == "gmail" && profile_missing {
        oauth::fetch_profile(&client, &token).unwrap_or_default()
    } else {
        oauth::Profile::default()
    };
    let signed_in_email = if profile.email.contains('@') {
        profile.email.clone()
    } else {
        claim_email
    };
    let email = mobile_oauth_account_email(&provider, &requested_email, &signed_in_email)?;
    let name = if !profile.name.is_empty() {
        profile.name.clone()
    } else {
        claim_name
    };

    let mut add_params = params.clone();
    let obj = add_params
        .as_object_mut()
        .ok_or_else(|| "params must be an object".to_string())?;
    obj.insert("email".to_string(), Value::String(email.clone()));
    obj.insert("provider".to_string(), Value::String(provider.clone()));
    // Save the client the code was exchanged with: the refresh token belongs
    // to it, whatever `client_id` the caller sent (Outlook ignores it).
    obj.insert(
        "client_id".to_string(),
        Value::String(client.client_id.clone()),
    );
    if opt_str(params, "display_name").is_empty() {
        let display_name = if name.is_empty() {
            email.clone()
        } else {
            name.clone()
        };
        obj.insert("display_name".to_string(), Value::String(display_name));
    }
    if opt_str(params, "sender_name").is_empty() && !name.is_empty() {
        obj.insert("sender_name".to_string(), Value::String(name));
    }
    let id = account_id(&email);
    if opt_str(params, "avatar_url").is_empty() && stored_avatar_url(data_dir, &id).is_empty() {
        // The provider's photo, stored locally. Should the download fail,
        // Google's picture is still usable remotely; no photo leaves the initials.
        let avatar_url = oauth::fetch_photo(
            &client,
            &token.access_token,
            &refresh_token,
            &profile.picture,
        )
        .and_then(|photo| {
            store_mobile_account_media(data_dir, &id, "avatars", photo.ext, &photo.bytes)
        })
        .unwrap_or(profile.picture);
        if !avatar_url.is_empty() {
            obj.insert("avatar_url".to_string(), Value::String(avatar_url));
        }
    }
    obj.insert(
        "access_token".to_string(),
        Value::String(token.access_token),
    );
    obj.insert("refresh_token".to_string(), Value::String(refresh_token));
    obj.insert("token_expires_at".to_string(), json!(token_expires_at));
    add_mobile_oauth_account(data_dir, &add_params)
}

/// The address a mobile OAuth sign-in saves its tokens under. A reconnect
/// names its mailbox in `requested`, but the browser can sign in to another
/// Google account than the one Meron hinted at: saving that one's tokens
/// under the requested mailbox would hand it someone else's mail, so a Gmail
/// sign-in must be the requested account. Outlook's id token names the
/// sign-in name, which can be an alias of the mailbox, so it is not checked.
/// The mobile app knows both refusals by how they start, to show its own
/// translated message (`isWrongGoogleAccountFailure`): keep them in step.
fn mobile_oauth_account_email(
    provider: &str,
    requested: &str,
    signed_in: &str,
) -> Result<String, String> {
    let requested = requested.trim();
    let signed_in = signed_in.trim();
    if provider == "gmail" && requested.contains('@') {
        // Not knowing who signed in is no proof it was the requested account.
        if !signed_in.contains('@') {
            return Err(format!(
                "Google did not say which account signed in: sign in with {requested} again."
            ));
        }
        if !requested.eq_ignore_ascii_case(signed_in) {
            return Err(format!(
                "Signed in to Google as {signed_in}, not {requested}: sign in with {requested} to reconnect it."
            ));
        }
    }
    let email = if requested.contains('@') {
        requested
    } else {
        signed_in
    };
    if !email.contains('@') {
        return Err("invalid email".to_string());
    }
    Ok(email.to_string())
}

/// The avatar an account already has, or "" for none (or no account yet).
fn stored_avatar_url(data_dir: &str, id: &str) -> String {
    with_mobile_db(data_dir, |conn| {
        Ok(conn
            .query_row(
                "SELECT avatar_url FROM accounts WHERE id = ?1",
                [id],
                |row| row.get::<_, String>(0),
            )
            .map(Value::String)
            .unwrap_or(Value::Null))
    })
    .ok()
    .and_then(|value| value.as_str().map(str::to_string))
    .unwrap_or_default()
}
