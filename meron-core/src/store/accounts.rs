use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::imap::{Creds, MessageHeader};

use super::DEFAULT_RSS_SYNC_INTERVAL_MINUTES;
use super::db::now_unix;

/// An account's conversation background.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind")]
pub enum ChatWallpaper {
    #[serde(rename = "preset")]
    Preset {
        #[serde(rename = "presetId")]
        preset_id: String,
    },
    #[serde(rename = "custom")]
    Custom { url: String },
}
/// How an account picks the signature appended to its outgoing mail: follow the
/// app-wide signature (the default when the pref is absent), send nothing, or
/// use one of this account's own signatures.
///
/// An account can keep several named `signatures`, one of them the default
/// (`defaultId`) that a new message or reply starts with; the composer offers
/// the rest. `html` mirrors the default's HTML, so a build that only knows a
/// single signature (an older desktop, the mobile app, a synced device) still
/// sends the right one, and its edits land on the default (see
/// [`AccountSignature::merged`]).
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountSignature {
    pub mode: SignatureMode,
    #[serde(default)]
    pub html: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signatures: Vec<NamedSignature>,
    #[serde(default, rename = "defaultId", skip_serializing_if = "Option::is_none")]
    pub default_id: Option<String>,
}

/// One of an account's signatures.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct NamedSignature {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub html: String,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum SignatureMode {
    #[default]
    Global,
    None,
    Custom,
}

impl SignatureMode {
    /// Parse a bridge-supplied mode string; unknown values are rejected so a
    /// typo can't silently disable a user's signature.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "global" => Some(Self::Global),
            "none" => Some(Self::None),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }
}

/// Upper bound on stored signature HTML. Generous enough for a rich signature
/// with a logo, small enough that a runaway paste can't bloat the prefs column.
pub const MAX_SIGNATURE_HTML: usize = 256 * 1024;
/// Upper bound on one account's named signatures.
pub const MAX_SIGNATURES: usize = 50;
/// Upper bound on a signature's name, in characters.
pub const MAX_SIGNATURE_NAME: usize = 200;
/// Upper bound on a signature's id, in bytes.
const MAX_SIGNATURE_ID: usize = 64;

impl AccountSignature {
    /// Validate a bridge `signature` param. `None`/null clears the override so
    /// the account falls back to the app-wide signature; an object is stored
    /// as-is (the `html` is kept even in `global`/`none` mode, so toggling the
    /// mode back doesn't lose what the user wrote).
    pub fn from_param(value: Option<&Value>) -> Result<Option<Self>, String> {
        Self::merged(value, None)
    }

    /// Validate a bridge `signature` param against the account's stored one.
    ///
    /// A param carrying `signatures` replaces the list. One without it comes
    /// from a writer that knows a single signature: its `html` is the default
    /// signature's, and every other signature is kept. Clearing the override
    /// (null) only resets the mode while there are signatures to keep.
    pub fn merged(value: Option<&Value>, existing: Option<&Self>) -> Result<Option<Self>, String> {
        let kept = existing.filter(|sig| !sig.signatures.is_empty());
        let value = match value {
            None | Some(Value::Null) => {
                return Ok(kept.map(|sig| Self {
                    mode: SignatureMode::Global,
                    ..sig.clone()
                }));
            }
            Some(value) => value,
        };
        let obj = value
            .as_object()
            .ok_or_else(|| "signature must be an object".to_string())?;
        let mode = obj
            .get("mode")
            .and_then(Value::as_str)
            .and_then(SignatureMode::parse)
            .ok_or_else(|| "unknown signature mode".to_string())?;
        let html = checked_signature_html(obj.get("html"))?;

        let mut out = match obj.get("signatures") {
            Some(list) => {
                let signatures = parse_named_signatures(list)?;
                let default_id = obj
                    .get("defaultId")
                    .and_then(Value::as_str)
                    .filter(|id| signatures.iter().any(|sig| sig.id == *id))
                    .map(str::to_string);
                Self {
                    mode,
                    html,
                    signatures,
                    default_id,
                }
            }
            None => {
                let mut out = Self {
                    mode,
                    html,
                    ..kept.cloned().unwrap_or_default()
                };
                out.apply_legacy_html();
                out
            }
        };
        out.normalize();
        // Following the app-wide signature with nothing of its own to keep is
        // no override at all.
        let empty =
            out.mode == SignatureMode::Global && out.html.is_empty() && out.signatures.is_empty();
        Ok((!empty).then_some(out))
    }

    /// A single-signature writer's `html` lands on the default signature; with
    /// none chosen yet, a custom one joins the list as the new default rather
    /// than overwriting a signature it never saw.
    fn apply_legacy_html(&mut self) {
        if self.signatures.is_empty() {
            return;
        }
        let html = self.html.clone();
        if let Some(sig) = self.default_signature_mut() {
            sig.html = html;
        } else if self.mode == SignatureMode::Custom && self.signatures.len() < MAX_SIGNATURES {
            let id = uuid::Uuid::new_v4().to_string();
            self.signatures.push(NamedSignature {
                id: id.clone(),
                name: String::new(),
                html: self.html.clone(),
            });
            self.default_id = Some(id);
        }
    }

    /// A custom mode always has a default while there are signatures, and
    /// `html` mirrors it.
    fn normalize(&mut self) {
        if self.default_signature_mut().is_none() {
            self.default_id = None;
        }
        if self.mode == SignatureMode::Custom && self.default_id.is_none() {
            self.default_id = self.signatures.first().map(|sig| sig.id.clone());
        }
        if let Some(html) = self.default_signature_mut().map(|sig| sig.html.clone()) {
            self.html = html;
        }
    }

    fn default_signature_mut(&mut self) -> Option<&mut NamedSignature> {
        let id = self.default_id.as_deref()?;
        self.signatures.iter_mut().find(|sig| sig.id == id)
    }
}

fn checked_signature_html(value: Option<&Value>) -> Result<String, String> {
    let html = value.and_then(Value::as_str).unwrap_or_default();
    if html.len() > MAX_SIGNATURE_HTML {
        return Err("signature is too large".to_string());
    }
    Ok(html.trim().to_string())
}

fn parse_named_signatures(value: &Value) -> Result<Vec<NamedSignature>, String> {
    let list = value
        .as_array()
        .ok_or_else(|| "signatures must be an array".to_string())?;
    if list.len() > MAX_SIGNATURES {
        return Err(format!(
            "an account can keep at most {MAX_SIGNATURES} signatures"
        ));
    }
    let mut seen = std::collections::HashSet::new();
    list.iter()
        .map(|item| {
            let obj = item
                .as_object()
                .ok_or_else(|| "each signature must be an object".to_string())?;
            let id = obj
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default();
            if id.is_empty() || id.len() > MAX_SIGNATURE_ID {
                return Err("each signature needs an id".to_string());
            }
            if !seen.insert(id.to_string()) {
                return Err("signature ids must be unique".to_string());
            }
            let name = obj
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            if name.chars().count() > MAX_SIGNATURE_NAME {
                return Err("signature name is too long".to_string());
            }
            Ok(NamedSignature {
                id: id.to_string(),
                name: name.to_string(),
                html: checked_signature_html(obj.get("html"))?,
            })
        })
        .collect()
}

// ---- Accounts ---------------------------------------------------------------

/// A send-as identity for an account: an address the user owns and an optional
/// From display name. A blank `name` falls back to the account's `sender_name`
/// when composing. Purely local — meron cannot check whether the provider will
/// accept the address, and providers that authorize senders themselves (Gmail's
/// "Send mail as") rewrite the `From` of anything they haven't verified.
///
/// `send_via` links the alias to another of the user's accounts: mail from the
/// alias goes out through that account's SMTP server and credentials, while
/// drafts, threading and the Sent copy stay with the account the alias belongs
/// to. It is for a mailbox that receives forwarded mail for an address it
/// cannot send as itself (an archive Gmail collecting `contact@` of a custom
/// domain). Empty sends through the alias's own account.
///
/// `smtp` is the other way to do the same: a submission server of the alias's
/// own, for an address that has no mailbox to add as an account (a forwarding
/// service plus an SMTP relay). It takes precedence over `send_via`, and only
/// [`set_alias_smtp`] changes it: its password sits in the secret store, and a
/// list saved over the aliases must not be able to point it at another server.
#[derive(Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Alias {
    pub email: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub send_via: String,
    #[serde(
        default,
        deserialize_with = "lenient_pref",
        skip_serializing_if = "Option::is_none"
    )]
    pub smtp: Option<AliasSmtp>,
}

/// An alias's own submission server. The password is not here: it is stored
/// under [`alias_smtp_secret_key`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AliasSmtp {
    pub host: String,
    pub port: u16,
    /// `tls` (implicit), `starttls`, or `none`.
    #[serde(default)]
    pub security: String,
    /// The login; empty submits without authenticating.
    #[serde(default)]
    pub user: String,
}

impl AliasSmtp {
    /// Trimmed, with an unknown security read as implicit TLS; `None` when it
    /// names no server.
    pub fn normalized(mut self) -> Option<Self> {
        self.host = self.host.trim().trim_end_matches('.').to_string();
        self.user = self.user.trim().to_string();
        self.security = match self.security.trim().to_ascii_lowercase().as_str() {
            "starttls" => "starttls",
            "none" => "none",
            _ => "tls",
        }
        .to_string();
        if self.port == 0 {
            self.port = if self.security == "tls" { 465 } else { 587 };
        }
        (!self.host.is_empty()).then_some(self)
    }
}

/// How mail from one of an account's addresses is submitted, when not through
/// the account's own server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AliasTransport {
    /// Through another account's server and credentials.
    Account(String),
    /// Through the alias's own server.
    Smtp(AliasSmtp),
}

/// Where the password of an alias's own SMTP server is stored, in the same
/// secret store as account passwords. The prefix keeps it out of the account
/// id namespace. The key names the server too (host, port, security and
/// login), so a password is only ever found for the server it was saved for:
/// the alias list is synced between devices, and a server set on another
/// device must not be handed the password this one saved for the old server.
pub fn alias_smtp_secret_key(account: &str, email: &str, smtp: &AliasSmtp) -> String {
    use sha2::{Digest, Sha256};
    let smtp = smtp.clone().normalized().unwrap_or_default();
    let server = format!(
        "{}\0{}\0{}\0{}",
        smtp.host.to_lowercase(),
        smtp.port,
        smtp.security,
        smtp.user
    );
    let digest: String = Sha256::digest(server.as_bytes())
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!(
        "alias-smtp:{account}:{}:{digest}",
        email.trim().to_lowercase()
    )
}

/// Deserialize one pref leniently: a value serde cannot read into `T` — hand
/// edited, restored from a newer build, corrupted — becomes `None` (so that
/// pref falls back to its default) instead of failing the whole object and
/// silently resetting every *other* pref alongside it.
fn lenient_pref<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).ok())
}

/// User-editable per-account preferences, stored as the `prefs` JSON column.
/// Every field is optional so unset means "use the default" (resolved in code,
/// e.g. by engine); add a new pref by adding a field — no schema migration.
/// Every field also decodes leniently (see [`lenient_pref`]), so one unreadable
/// pref cannot take the rest of the account's settings down with it.
#[derive(Default, Deserialize)]
#[serde(default)]
struct AccountPrefs {
    /// Whether remote inline images load; `None` = engine default (RSS on, mail off).
    #[serde(deserialize_with = "lenient_pref")]
    load_remote_images: Option<bool>,
    /// Whether this account's inbox folds into the unified inbox; default on.
    #[serde(deserialize_with = "lenient_pref")]
    included_in_unified: Option<bool>,
    /// Whether new-mail desktop notifications are suppressed; default off.
    #[serde(deserialize_with = "lenient_pref")]
    muted: Option<bool>,
    /// Whether automatic mail/feed checking is paused; default off.
    #[serde(deserialize_with = "lenient_pref")]
    paused: Option<bool>,
    /// Whether conversation bubbles render original HTML when available; default on.
    #[serde(deserialize_with = "lenient_pref")]
    conversation_html: Option<bool>,
    /// Whether Meron uploads its own Sent copy after SMTP send. None = provider default.
    #[serde(deserialize_with = "lenient_pref")]
    save_sent_copy: Option<bool>,
    /// RSS automatic sync interval in minutes; default 60.
    #[serde(deserialize_with = "lenient_pref")]
    rss_sync_interval_minutes: Option<u64>,
    /// How many of the newest articles each feed keeps unless it sets its own
    /// limit; unset or 0 keeps all. This device's alone, like the feeds' own.
    #[serde(deserialize_with = "lenient_pref")]
    rss_retention_limit: Option<u64>,
    /// Send-as identities (besides the primary address); default none.
    #[serde(deserialize_with = "lenient_pref")]
    aliases: Option<Vec<Alias>>,
    /// Per-account chat background; unset uses the app's default wallpaper.
    #[serde(deserialize_with = "lenient_pref")]
    chat_wallpaper: Option<ChatWallpaper>,
    /// Signature override; unset follows the app-wide signature setting.
    #[serde(deserialize_with = "lenient_pref")]
    signature: Option<AccountSignature>,
    /// Account colour as `#rrggbb`, marking the account's rows in lists that
    /// mix accounts; unset shows no colour.
    #[serde(deserialize_with = "lenient_pref")]
    color: Option<String>,
    /// The synced calendar this account's accepted invitations are filed in,
    /// empty for this device; unset follows the app-wide choice.
    #[serde(deserialize_with = "lenient_pref")]
    invite_calendar: Option<String>,
    /// What its new mail starts with; unset adds nothing.
    #[serde(deserialize_with = "lenient_pref")]
    compose_defaults: Option<ComposeDefaults>,
}

/// The addresses an account's new messages, replies and forwards start with.
/// An empty one adds nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ComposeDefaults {
    /// The alias mail is sent from unless it answers mail to another of the
    /// account's addresses. Empty, or no longer an alias, is the account's own
    /// address.
    #[serde(default)]
    pub from: String,
    /// The rest are address lists.
    #[serde(default)]
    pub reply_to: String,
    #[serde(default)]
    pub cc: String,
    #[serde(default)]
    pub bcc: String,
}

impl AccountPrefs {
    fn parse(json: &str) -> Self {
        serde_json::from_str(json).unwrap_or_default()
    }

    /// Resolve the effective "load remote images" value for an engine.
    fn images_enabled(&self, engine: &str) -> bool {
        self.load_remote_images.unwrap_or(engine == "rss")
    }

    /// Whether the account participates in the unified inbox (default true).
    fn in_unified(&self) -> bool {
        self.included_in_unified.unwrap_or(true)
    }

    /// Whether desktop notifications are suppressed for this account (default false).
    fn is_muted(&self) -> bool {
        self.muted.unwrap_or(false)
    }

    /// Whether automatic checking is paused for this account (default false).
    fn is_paused(&self) -> bool {
        self.paused.unwrap_or(false)
    }

    /// Whether conversation bubbles use HTML mode for messages with HTML.
    fn conversation_html(&self) -> bool {
        self.conversation_html.unwrap_or(true)
    }

    fn save_sent_copy(&self) -> Option<bool> {
        self.save_sent_copy
    }

    /// RSS automatic sync interval in minutes.
    fn rss_sync_interval_minutes(&self) -> u64 {
        self.rss_sync_interval_minutes
            .unwrap_or(DEFAULT_RSS_SYNC_INTERVAL_MINUTES)
    }

    /// Configured send-as aliases (never the primary address).
    fn aliases(&self) -> Vec<Alias> {
        self.aliases.clone().unwrap_or_default()
    }
}

/// Normalize an account colour to lowercase `#rrggbb`, or `None` when it is
/// not one. Shared by every platform's `account.setColor`.
pub fn normalize_account_color(raw: &str) -> Option<String> {
    let hex = raw.trim().strip_prefix('#')?;
    (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("#{}", hex.to_ascii_lowercase()))
}

/// Set or clear (`None`, or an empty string) an account's colour. Anything
/// other than `#rrggbb` is rejected rather than stored.
pub fn set_account_color(conn: &Connection, id: &str, color: Option<&str>) -> Result<()> {
    let value = match color.map(str::trim).filter(|c| !c.is_empty()) {
        None => None,
        Some(raw) => Some(Value::String(
            normalize_account_color(raw)
                .ok_or_else(|| anyhow::anyhow!("account color must be #rrggbb"))?,
        )),
    };
    set_account_pref_json(conn, id, "color", value)
}

/// Non-secret account metadata persisted on connect, alongside `Creds`.
pub struct AccountMeta {
    pub engine: String,
    pub provider: String,
    pub email: String,
    pub display_name: String,
    pub avatar_url: String,
    pub sender_name: String,
}

fn creds_to_config(creds: &Creds) -> String {
    json!({
        "host": creds.host,
        "port": creds.port,
        "user": creds.user,
        "tls": creds.tls,
        "starttls": creds.starttls,
        "smtp_host": creds.smtp_host,
        "smtp_port": creds.smtp_port,
        "smtp_tls": creds.smtp_tls,
        "smtp_starttls": creds.smtp_starttls,
        "auth_type": creds.auth_type,
        "token_expires_at": creds.token_expires_at,
        "oauth_client_id": creds.oauth_client_id,
        "oauth_client_secret": creds.oauth_client_secret,
        "oauth_token_url": creds.oauth_token_url,
        "oauth_scope": creds.oauth_scope,
        "proxy": creds.proxy.to_json(),
        "cert_pin": creds.cert_pin,
        "smtp_cert_pin": creds.smtp_cert_pin,
        "rejected_grant": creds.rejected_grant,
    })
    .to_string()
}

/// Pins are stored as hex strings; absent, null and empty all mean "no pin"
/// (accounts written before pinning existed have no key at all).
fn config_cert_pin(config: &serde_json::Value, key: &str) -> Option<String> {
    config[key]
        .as_str()
        .map(str::trim)
        .filter(|pin| !pin.is_empty())
        .map(|pin| pin.to_ascii_lowercase())
}

fn config_to_creds(json: &str) -> Creds {
    let v: serde_json::Value = serde_json::from_str(json).unwrap_or_else(|_| json!({}));
    Creds {
        host: v["host"].as_str().unwrap_or("").to_string(),
        port: v["port"].as_u64().unwrap_or(993) as u16,
        user: v["user"].as_str().unwrap_or("").to_string(),
        password: String::new(),
        tls: v["tls"].as_bool().unwrap_or(true),
        starttls: v["starttls"].as_bool().unwrap_or(false),
        smtp_host: v["smtp_host"].as_str().unwrap_or("").to_string(),
        smtp_port: v["smtp_port"].as_u64().unwrap_or(587) as u16,
        smtp_tls: v["smtp_tls"].as_bool().unwrap_or(true),
        smtp_starttls: v["smtp_starttls"].as_bool().unwrap_or(false),
        auth_type: v["auth_type"].as_str().unwrap_or("password").to_string(),
        access_token: None,
        refresh_token: None,
        token_expires_at: v["token_expires_at"].as_i64().unwrap_or(0),
        oauth_client_id: v["oauth_client_id"].as_str().unwrap_or("").to_string(),
        oauth_client_secret: v["oauth_client_secret"].as_str().unwrap_or("").to_string(),
        oauth_token_url: v["oauth_token_url"].as_str().unwrap_or("").to_string(),
        oauth_scope: v["oauth_scope"].as_str().unwrap_or("").to_string(),
        // Accounts written before proxy support have no key here, which parses
        // as "follow the app-wide setting".
        proxy: crate::proxy::ProxyChoice::from_json(&v["proxy"]),
        cert_pin: config_cert_pin(&v, "cert_pin"),
        smtp_cert_pin: config_cert_pin(&v, "smtp_cert_pin"),
        rejected_grant: v["rejected_grant"]
            .as_str()
            .filter(|fingerprint| !fingerprint.is_empty())
            .map(str::to_string),
    }
}

/// Persist account connection metadata so IDLE can auto-resume on restart.
/// Secrets (IMAP password, OAuth tokens) are NOT written here — they live in the
/// OS keychain. Mail connection fields are packed into the `config` column.
pub fn upsert_account(
    conn: &Connection,
    id: &str,
    meta: &AccountMeta,
    creds: &Creds,
) -> Result<()> {
    let now = now_unix();
    conn.execute(
        "INSERT INTO accounts(id, engine, provider, email, display_name, avatar_url, config, created_at, updated_at, sender_name, sort_order)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, ?9, COALESCE((SELECT MAX(sort_order) + 1 FROM accounts), 0))
         ON CONFLICT(id) DO UPDATE SET
           engine       = excluded.engine,
           provider     = excluded.provider,
           email        = excluded.email,
           display_name = excluded.display_name,
           -- An empty avatar means unspecified, not cleared: the account edit
           -- paths (server settings, reconnect) re-run this upsert without one
           -- and would otherwise wipe a custom avatar. account.setAvatar is how
           -- an avatar is set or cleared.
           avatar_url   = CASE WHEN excluded.avatar_url = '' THEN accounts.avatar_url
                               ELSE excluded.avatar_url END,
           config       = excluded.config,
           updated_at   = excluded.updated_at,
           sender_name = excluded.sender_name",
        params![
            id,
            meta.engine,
            meta.provider,
            meta.email,
            meta.display_name,
            meta.avatar_url,
            creds_to_config(creds),
            now,
            meta.sender_name,
        ],
    )?;
    // A successful local connect, reconnect, or OAuth sign-in completes setup
    // on this device, clearing the "From sync" badge.
    conn.execute(
        "DELETE FROM sync_received_accounts WHERE account = ?1",
        params![id],
    )?;
    Ok(())
}

/// Rewrite only the connection `config` (e.g. a refreshed OAuth `token_expires_at`)
/// without disturbing the account's display metadata or prefs.
pub fn save_account_config(conn: &Connection, id: &str, creds: &Creds) -> Result<()> {
    conn.execute(
        "UPDATE accounts SET config = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, creds_to_config(creds), now_unix()],
    )?;
    Ok(())
}

/// Record the fingerprint of a refresh token the provider refused (see
/// [`Creds::rejected_grant`]). Touches only that key, so it cannot undo a save
/// that landed while the refused request was in flight.
pub fn set_account_rejected_grant(conn: &Connection, id: &str, fingerprint: &str) -> Result<()> {
    conn.execute(
        "UPDATE accounts
            SET config = json_set(config, '$.rejected_grant', ?2), updated_at = ?3
          WHERE id = ?1",
        params![id, fingerprint, now_unix()],
    )?;
    Ok(())
}

/// Persist the per-account "load remote images" preference (explicit on/off),
/// overriding the engine default. `json_set` updates just this key in place, so
/// other prefs are untouched.
pub fn set_load_remote_images(conn: &Connection, id: &str, enabled: bool) -> Result<()> {
    set_account_pref(conn, id, "load_remote_images", enabled)
}

/// Set a boolean field in an account's `prefs` JSON column. `key` is a top-level
/// pref name (e.g. "muted", "paused", "included_in_unified"); unset keys resolve
/// to their code default in `AccountPrefs`, so no schema migration is needed.
pub fn set_account_pref(conn: &Connection, id: &str, key: &str, enabled: bool) -> Result<()> {
    let path = format!("$.{key}");
    conn.execute(
        "UPDATE accounts
         SET prefs = json_set(prefs, ?2, json(?3)), updated_at = ?4
         WHERE id = ?1",
        params![id, path, if enabled { "true" } else { "false" }, now_unix()],
    )?;
    Ok(())
}

/// Replace just the proxy entry in an account's connection `config`, leaving
/// the rest of the JSON (hosts, ports, OAuth metadata) untouched.
pub fn set_account_proxy(
    conn: &Connection,
    id: &str,
    choice: &crate::proxy::ProxyChoice,
) -> Result<()> {
    conn.execute(
        "UPDATE accounts
         SET config = json_set(config, '$.proxy', json(?2)), updated_at = ?3
         WHERE id = ?1",
        params![id, choice.to_json().to_string(), now_unix()],
    )?;
    Ok(())
}

/// Replace just the certificate pins in an account's connection `config`. Used
/// when the user accepts a server certificate for an account that already
/// exists, so the pin lands without re-entering the password. `None` clears the
/// pin for that server.
pub fn set_account_cert_pins(
    conn: &Connection,
    id: &str,
    cert_pin: Option<&str>,
    smtp_cert_pin: Option<&str>,
) -> Result<()> {
    conn.execute(
        "UPDATE accounts
         SET config = json_set(config, '$.cert_pin', ?2, '$.smtp_cert_pin', ?3), updated_at = ?4
         WHERE id = ?1",
        params![id, cert_pin, smtp_cert_pin, now_unix()],
    )?;
    Ok(())
}

/// Set a numeric field in an account's `prefs` JSON column.
pub fn set_account_pref_u64(conn: &Connection, id: &str, key: &str, value: u64) -> Result<()> {
    let path = format!("$.{key}");
    conn.execute(
        "UPDATE accounts
         SET prefs = json_set(prefs, ?2, json(?3)), updated_at = ?4
         WHERE id = ?1",
        params![id, path, value.to_string(), now_unix()],
    )?;
    Ok(())
}

/// Set or clear a JSON field in an account's `prefs` column. `None` removes the
/// key so callers can return to the code default without storing sentinel data.
pub fn set_account_pref_json(
    conn: &Connection,
    id: &str,
    key: &str,
    value: Option<Value>,
) -> Result<()> {
    let path = format!("$.{key}");
    match value {
        Some(value) => {
            conn.execute(
                "UPDATE accounts
                 SET prefs = json_set(prefs, ?2, json(?3)), updated_at = ?4
                 WHERE id = ?1",
                params![id, path, value.to_string(), now_unix()],
            )?;
        }
        None => {
            conn.execute(
                "UPDATE accounts
                 SET prefs = json_remove(prefs, ?2), updated_at = ?3
                 WHERE id = ?1",
                params![id, path, now_unix()],
            )?;
        }
    }
    Ok(())
}

/// Replace an account's send-as aliases from a list a client sent: entries
/// trimmed, blank and repeated addresses dropped, a link to the account itself
/// cleared. Each alias keeps the SMTP server stored for its address, whatever
/// the list says (see [`Alias::smtp`]). Returns the secret keys of the servers
/// whose alias is gone, for the caller to delete from the secret store.
pub fn replace_account_aliases(
    conn: &Connection,
    id: &str,
    incoming: Vec<Alias>,
) -> Result<Vec<String>> {
    let stored = account_aliases(conn, id)?;
    let stored_smtp = |email: &str| {
        stored
            .iter()
            .find(|alias| alias.email.trim().eq_ignore_ascii_case(email))
            .and_then(|alias| alias.smtp.clone())
    };
    let mut seen = std::collections::HashSet::new();
    let aliases: Vec<Alias> = incoming
        .into_iter()
        .filter_map(|alias| {
            let email = alias.email.trim().to_string();
            if email.is_empty() || !seen.insert(email.to_lowercase()) {
                return None;
            }
            let smtp = stored_smtp(&email);
            let send_via = alias.send_via.trim();
            let send_via = if smtp.is_some() || send_via == id {
                String::new()
            } else {
                send_via.to_string()
            };
            Some(Alias {
                name: alias.name.trim().to_string(),
                email,
                send_via,
                smtp,
            })
        })
        .collect();
    set_account_aliases(conn, id, &aliases)?;
    Ok(stored
        .iter()
        .filter(|alias| !seen.contains(&alias.email.trim().to_lowercase()))
        .filter_map(|alias| {
            let smtp = alias.smtp.as_ref()?;
            Some(alias_smtp_secret_key(id, &alias.email, smtp))
        })
        .collect())
}

/// Give one of an account's aliases its own SMTP server, or take it away with
/// `None`. Setting one drops the alias's `send_via`. False when the account
/// has no such alias.
pub fn set_alias_smtp(
    conn: &Connection,
    id: &str,
    email: &str,
    smtp: Option<AliasSmtp>,
) -> Result<bool> {
    let mut aliases = account_aliases(conn, id)?;
    let Some(alias) = aliases
        .iter_mut()
        .find(|alias| alias.email.trim().eq_ignore_ascii_case(email.trim()))
    else {
        return Ok(false);
    };
    if smtp.is_some() {
        alias.send_via.clear();
    }
    alias.smtp = smtp;
    set_account_aliases(conn, id, &aliases)?;
    Ok(true)
}

/// The secret keys of every alias SMTP server an account has, for removing the
/// account.
pub fn alias_smtp_secret_keys(conn: &Connection, id: &str) -> Vec<String> {
    account_aliases(conn, id)
        .unwrap_or_default()
        .iter()
        .filter_map(|alias| {
            let smtp = alias.smtp.as_ref()?;
            Some(alias_smtp_secret_key(id, &alias.email, smtp))
        })
        .collect()
}

/// Replace an account's send-as aliases (the whole list). Stored in the `prefs`
/// JSON `aliases` key via `json_set`, leaving other prefs untouched. Entries are
/// normalized by the caller (see [`replace_account_aliases`]).
pub fn set_account_aliases(conn: &Connection, id: &str, aliases: &[Alias]) -> Result<()> {
    conn.execute(
        "UPDATE accounts
         SET prefs = json_set(prefs, '$.aliases', json(?2)), updated_at = ?3
         WHERE id = ?1",
        params![id, json!(aliases).to_string(), now_unix()],
    )?;
    Ok(())
}

/// An account's stored signature choice, `None` when it follows the app-wide one.
pub fn account_signature(conn: &Connection, id: &str) -> Result<Option<AccountSignature>> {
    let prefs: Option<String> = conn
        .query_row(
            "SELECT prefs FROM accounts WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(prefs.and_then(|prefs| AccountPrefs::parse(&prefs).signature))
}

/// Set an account's signature from a bridge `signature` param, merged with the
/// stored one (see [`AccountSignature::merged`]). Shared by every platform's
/// `account.setSignature`.
pub fn set_account_signature(
    conn: &Connection,
    id: &str,
    value: Option<&Value>,
) -> Result<(), String> {
    let existing = account_signature(conn, id).map_err(|err| err.to_string())?;
    let signature = AccountSignature::merged(value, existing.as_ref())?;
    set_account_pref_json(conn, id, "signature", signature.map(|sig| json!(sig)))
        .map_err(|err| err.to_string())
}

/// Set the addresses an account's new mail starts with, trimmed; all empty
/// clears them.
pub fn set_account_compose_defaults(
    conn: &Connection,
    id: &str,
    defaults: &ComposeDefaults,
) -> Result<()> {
    let defaults = ComposeDefaults {
        from: defaults.from.trim().to_string(),
        reply_to: defaults.reply_to.trim().to_string(),
        cc: defaults.cc.trim().to_string(),
        bcc: defaults.bcc.trim().to_string(),
    };
    let value = (defaults != ComposeDefaults::default()).then(|| json!(defaults));
    set_account_pref_json(conn, id, "compose_defaults", value)
}

/// An account's configured send-as aliases, for validating/labelling an outgoing
/// From against addresses the user actually owns.
pub fn account_aliases(conn: &Connection, id: &str) -> Result<Vec<Alias>> {
    let prefs: Option<String> = conn
        .query_row(
            "SELECT prefs FROM accounts WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(match prefs {
        Some(prefs) => AccountPrefs::parse(&prefs).aliases(),
        None => Vec::new(),
    })
}

/// Resolve the `From` address and display name for an outgoing message, shared
/// by desktop and mobile so both honor the same send-as rules.
///
/// An account may send as its own address, as the mailbox login, or as any
/// configured alias; an empty request means "the account's own address". The
/// account address and the login are separate fields (a custom IMAP account
/// carries both, and they differ whenever the server authenticates by user
/// name), so both count as identities the user owns.
///
/// An address that is none of those is an error rather than a silent
/// substitution: quietly rewriting the sender is how a message goes out as the
/// wrong identity without anyone noticing. Note that a provider can still
/// override the `From` we transmit — Gmail rewrites it to the authenticated
/// address unless the alias is verified in its own settings — which is outside
/// what this can enforce.
pub fn resolve_send_from(
    conn: &Connection,
    id: &str,
    login_user: &str,
    requested_from: &str,
) -> Result<(String, String)> {
    let (email, sender_name) = conn
        .query_row(
            "SELECT email, sender_name FROM accounts WHERE id = ?1",
            params![id],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                    row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                ))
            },
        )
        .optional()?
        .unwrap_or_default();

    let login = login_user.trim();
    // Mirrors `account.list`, which falls back to the login when the account
    // was stored without an explicit address.
    let primary = if email.trim().is_empty() {
        login
    } else {
        email.trim()
    };

    let requested = requested_from.trim().to_lowercase();
    if requested.is_empty() || requested == primary.to_lowercase() {
        return Ok((primary.to_string(), sender_name));
    }
    if requested == login.to_lowercase() {
        return Ok((login.to_string(), sender_name));
    }
    match account_aliases(conn, id)?
        .into_iter()
        .find(|alias| alias.email.trim().to_lowercase() == requested)
    {
        Some(alias) => {
            let name = if alias.name.trim().is_empty() {
                sender_name
            } else {
                alias.name
            };
            Ok((alias.email.trim().to_string(), name))
        }
        None => Err(anyhow::anyhow!(
            "{} is not an address this account can send from",
            requested_from.trim()
        )),
    }
}

/// How mail `id` sends from `from_addr` is submitted when not through `id`'s
/// own server: the alias's own SMTP server, or the account its `send_via`
/// names while that is another mail account that still exists. `None` sends
/// through `id` itself.
pub fn alias_transport(
    conn: &Connection,
    id: &str,
    from_addr: &str,
) -> Result<Option<AliasTransport>> {
    let from = from_addr.trim().to_lowercase();
    if from.is_empty() {
        return Ok(None);
    }
    let Some(alias) = account_aliases(conn, id)?
        .into_iter()
        .find(|alias| alias.email.trim().to_lowercase() == from)
    else {
        return Ok(None);
    };
    if let Some(smtp) = alias.smtp.and_then(AliasSmtp::normalized) {
        return Ok(Some(AliasTransport::Smtp(smtp)));
    }
    let via = alias.send_via.trim();
    if via.is_empty() || via == id {
        return Ok(None);
    }
    let exists = conn
        .query_row(
            "SELECT 1 FROM accounts WHERE id = ?1 AND engine = 'mail'",
            params![via],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    Ok(exists.then(|| AliasTransport::Account(via.to_string())))
}

/// The account's own email addresses (primary + send-as aliases), lowercased, for
/// detecting which cached messages were sent *by* this account.
pub fn self_addrs(conn: &Connection, id: &str) -> std::collections::HashSet<String> {
    let mut addrs = std::collections::HashSet::new();
    if let Ok(Some(email)) = conn
        .query_row(
            "SELECT email FROM accounts WHERE id = ?1",
            params![id],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()
        .map(Option::flatten)
    {
        let email = email.trim().to_lowercase();
        if !email.is_empty() {
            addrs.insert(email);
        }
    }
    for alias in account_aliases(conn, id).unwrap_or_default() {
        let email = alias.email.trim().to_lowercase();
        if !email.is_empty() {
            addrs.insert(email);
        }
    }
    addrs
}

/// Every address the user owns, across all accounts (primary + send-as aliases),
/// lowercased. A reply excludes all of them rather than only the replying
/// account's: mail addressed to two of the user's own addresses should not come
/// back to either of them.
pub fn all_self_addrs(conn: &Connection) -> std::collections::HashSet<String> {
    self_addrs_except(conn, None)
}

/// The addresses of every account but `id` (primary + send-as aliases),
/// lowercased: whose mail is another account's, even when `id` can send as the
/// same address. Every address is another account's to the local account,
/// which takes all of them on (and is read from the archive store, where it is
/// the only account). `id`'s own primary address stays out even when another
/// account can send as it: mail from it is still `id`'s own.
pub fn other_self_addrs(conn: &Connection, id: &str) -> std::collections::HashSet<String> {
    if super::is_local_account(id) {
        return all_self_addrs(conn);
    }
    let mut addrs = self_addrs_except(conn, Some(id));
    if let Ok(Some(email)) = conn
        .query_row(
            "SELECT email FROM accounts WHERE id = ?1",
            params![id],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()
        .map(Option::flatten)
    {
        addrs.remove(&email.trim().to_lowercase());
    }
    addrs
}

fn self_addrs_except(conn: &Connection, except: Option<&str>) -> std::collections::HashSet<String> {
    let mut addrs = std::collections::HashSet::new();
    let Ok(mut stmt) = conn.prepare("SELECT id, email, prefs FROM accounts") else {
        return addrs;
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<String>>(2)?,
        ))
    }) else {
        return addrs;
    };
    for row in rows.flatten() {
        let (id, email, prefs) = row;
        if except == Some(id.as_str()) {
            continue;
        }
        let mut candidates = vec![email.unwrap_or_default()];
        if let Some(prefs) = prefs {
            candidates.extend(
                AccountPrefs::parse(&prefs)
                    .aliases()
                    .into_iter()
                    .map(|alias| alias.email),
            );
        }
        for candidate in candidates {
            let email = candidate.trim().to_lowercase();
            if !email.is_empty() {
                addrs.insert(email);
            }
        }
    }
    addrs
}

/// Whether a cached message is one this account sent: it lives in a Sent mailbox
/// — a copy filed there is outbound by definition, even when it was sent from an
/// alias meron doesn't know about (e.g. a webmail send-as) — or its From is one
/// of the account's own addresses (primary or configured send-as alias).
///
/// The address match alone can't settle direction: a shared address configured
/// here as an alias is also used by colleagues, whose mail then looks like ours.
/// `delivered` (see [`crate::parse::Message::delivered`]) is the veto — a copy
/// carrying delivery headers was received, not written here — and unlike the
/// mailbox it sits in, it stays true after the message is archived or moved.
/// Pass false when the body isn't cached and the headers are unknown.
///
/// `mine` comes from [`self_addrs`]; `folder` is the message's source mailbox.
pub fn is_outgoing(
    mine: &std::collections::HashSet<String>,
    folder: &str,
    from_addr: &str,
    delivered: bool,
) -> bool {
    if crate::imap::looks_like_sent(folder) {
        return true;
    }
    is_outgoing_by_sender(mine, from_addr, delivered)
}

/// [`is_outgoing`] for a message of `account`. A local folder's name is the
/// user's own choice, not a server's Sent mailbox, so there only the sender
/// and delivery headers decide.
pub fn account_message_is_outgoing(
    account: &str,
    mine: &std::collections::HashSet<String>,
    folder: &str,
    from_addr: &str,
    delivered: bool,
) -> bool {
    if super::is_local_account(account) {
        return is_outgoing_by_sender(mine, from_addr, delivered);
    }
    is_outgoing(mine, folder, from_addr, delivered)
}

/// Whether `folder` is `account`'s Sent mailbox, where every message is one
/// the account sent: by its SPECIAL-USE flag or, failing one, its name, so a
/// localized Sent folder counts and a `Sent` the server flags as something
/// else does not. A local folder's name is the user's own choice, never a
/// server's Sent mailbox.
pub fn in_sent_mailbox(conn: &Connection, account: &str, folder: &str) -> bool {
    let role = super::folder_role(conn, account, folder)
        .unwrap_or_else(|_| super::classify_folder_role(folder, None).to_string());
    is_sent_mailbox_role(account, &role)
}

/// [`in_sent_mailbox`] for a folder whose role (see [`super::folder_role`]) is
/// already known; the role already falls back to the folder's name.
pub fn is_sent_mailbox_role(account: &str, role: &str) -> bool {
    !super::is_local_account(account) && role == "sent"
}

fn is_outgoing_by_sender(
    mine: &std::collections::HashSet<String>,
    from_addr: &str,
    delivered: bool,
) -> bool {
    if delivered {
        return false;
    }
    let from = from_addr.trim().to_lowercase();
    !from.is_empty() && mine.contains(&from)
}

/// Rewrite the thread-card identity to show *the other party*: for messages this
/// account sent (see [`is_outgoing`]), replace `from_name`/`from_addr` with the
/// first recipient and record the count of additional recipients in
/// `recipient_overflow`. Inbound messages — and outbound ones with no usable
/// recipient (e.g. Bcc-only) — are left untouched. Display-only; these headers feed
/// the thread list, not the real message envelope. `folder` is the mailbox the
/// list was read from, used when a row doesn't carry its own source folder.
///
/// Junk display names (empty, or containing the address itself — some bots send
/// `From: "addr addr" <addr>`, and replies copy that into `To:`) are replaced by
/// the best name seen for that address anywhere in the cache, so the same thread
/// shows the same correspondent name in every folder.
pub fn apply_card_identity(
    conn: &Connection,
    account: &str,
    folder: &str,
    headers: &mut [MessageHeader],
) {
    let mine = self_addrs(conn, account);
    let mut name_cache: std::collections::HashMap<String, Option<String>> =
        std::collections::HashMap::new();
    for header in headers {
        let source_folder = if header.folder.is_empty() {
            folder
        } else {
            header.folder.as_str()
        };
        // Envelope headers carry no delivery headers, so the thread card keeps
        // the address match; the reader and reply paths read the cached body.
        if account_message_is_outgoing(account, &mine, source_folder, &header.from_addr, false)
            && let Some(first) = header.to.first().cloned()
        {
            header.recipient_overflow = (header.to.len() - 1) as u32;
            header.from_name = first.name;
            header.from_addr = first.addr;
        }
        let addr = header.from_addr.trim().to_lowercase();
        if addr.is_empty() || !is_junk_display_name(&header.from_name, &addr) {
            continue;
        }
        let resolved = name_cache
            .entry(addr.clone())
            .or_insert_with(|| known_display_name(conn, account, &addr));
        // No better name anywhere: clear the junk so the UI falls back to the
        // address local part rather than showing "addr addr".
        header.from_name = resolved.clone().unwrap_or_default();
    }
}

/// A display name that adds no information over the address: empty, or one that
/// embeds the address itself (`"addr"`, `"addr addr"`).
fn is_junk_display_name(name: &str, addr_lower: &str) -> bool {
    let name = name.trim().to_lowercase();
    name.is_empty() || name.contains(addr_lower)
}

/// Best human display name seen for `addr` across the account's cached messages:
/// the most recent non-empty sender name that isn't itself junk.
fn known_display_name(conn: &Connection, account: &str, addr_lower: &str) -> Option<String> {
    conn.query_row(
        "SELECT from_name FROM messages
         WHERE account = ?1 AND lower(from_addr) = ?2
           AND TRIM(COALESCE(from_name, '')) <> ''
           AND instr(lower(from_name), ?2) = 0
         ORDER BY id DESC LIMIT 1",
        params![account, addr_lower],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
}

/// Legacy no-op kept for the keychain-migration path: there are no plaintext
/// secret columns in the unified schema, so there is nothing to scrub.
pub fn scrub_account_secrets(_conn: &Connection, _id: &str) -> Result<()> {
    Ok(())
}

/// Mobile secret storage (no OS keychain). Persists a per-account JSON secret
/// blob in the app-private DB. Desktop uses the `secrets` keychain module
/// instead. Capture runs in the same SQLite transaction. Remote apply uses
/// this same function with `sync_state.applying = 1` in its transaction.
#[allow(dead_code)]
pub fn upsert_secret(conn: &Connection, account_id: &str, blob: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO account_secrets(account_id, blob) VALUES(?1, ?2)
         ON CONFLICT(account_id) DO UPDATE SET blob = excluded.blob",
        params![account_id, blob],
    )?;
    Ok(())
}

#[allow(dead_code)]
pub fn load_secret(conn: &Connection, account_id: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT blob FROM account_secrets WHERE account_id = ?1",
            params![account_id],
            |row| row.get::<_, String>(0),
        )
        .optional()?)
}

#[allow(dead_code)]
pub fn delete_secret(conn: &Connection, account_id: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM account_secrets WHERE account_id = ?1",
        params![account_id],
    )?;
    Ok(())
}

/// Remove an account and all of its cached state (mail folders/messages and rss
/// subscriptions/items) from the DB.
pub fn delete_account(conn: &Connection, id: &str) -> Result<()> {
    if !conn.is_autocommit() {
        return delete_account_rows(conn, id, false);
    }
    let tx = conn.unchecked_transaction()?;
    delete_account_rows(&tx, id, false)?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn delete_account_for_sync(conn: &Connection, id: &str) -> Result<()> {
    delete_account_rows(conn, id, true)
}

fn delete_account_rows(tx: &Connection, id: &str, applying_sync: bool) -> Result<()> {
    if !applying_sync {
        delete_secret(tx, id)?;
        super::forget_rule_account(tx, id)?;
    }
    super::park_view_account(tx, id)?;
    tx.execute("DELETE FROM accounts WHERE id = ?1", params![id])?;
    tx.execute(
        "DELETE FROM sync_received_accounts WHERE account = ?1",
        params![id],
    )?;
    tx.execute("DELETE FROM folders WHERE account = ?1", params![id])?;
    tx.execute("DELETE FROM messages WHERE account = ?1", params![id])?;
    tx.execute("DELETE FROM message_tags WHERE account = ?1", params![id])?;
    tx.execute("DELETE FROM rule_actions WHERE account = ?1", params![id])?;
    tx.execute(
        "DELETE FROM mail_search_hits WHERE account = ?1",
        params![id],
    )?;
    tx.execute(
        "DELETE FROM mail_search_snapshots WHERE account = ?1",
        params![id],
    )?;
    tx.execute(
        "DELETE FROM mail_search_pending WHERE account = ?1",
        params![id],
    )?;
    tx.execute("DELETE FROM folder_state WHERE account = ?1", params![id])?;
    tx.execute(
        "DELETE FROM uncached_unseen WHERE account = ?1",
        params![id],
    )?;
    tx.execute(
        "DELETE FROM removed_message_uids WHERE account = ?1",
        params![id],
    )?;
    tx.execute("DELETE FROM subscriptions WHERE account = ?1", params![id])?;
    tx.execute(
        "DELETE FROM observed_mail_identities WHERE account = ?1",
        params![id],
    )?;
    tx.execute(
        "DELETE FROM invite_responses WHERE account = ?1",
        params![id],
    )?;
    // Invitations the account accepted came with it; events typed in by
    // hand stay, unlinked.
    tx.execute(
        "DELETE FROM events WHERE account = ?1 AND invite_uid <> ''",
        params![id],
    )?;
    if !applying_sync {
        tx.execute(
            "UPDATE events SET account = '', thread_id = '', message_id = '' WHERE account = ?1",
            params![id],
        )?;
    }
    Ok(())
}

/// Load mail accounts (engine = 'mail') and their connection creds for IMAP/IDLE.
/// RSS accounts are skipped — they have no IMAP credentials.
pub fn load_accounts(conn: &Connection) -> Result<Vec<(String, Creds)>> {
    let mut stmt = conn.prepare("SELECT id, config FROM accounts WHERE engine = 'mail'")?;
    let rows = stmt.query_map([], |row| {
        let id: String = row.get(0)?;
        let config: String = row.get(1)?;
        Ok((id, config_to_creds(&config)))
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// One mail account's stored connection creds, or `None` when it does not
/// exist yet. Used when saving an account has to preserve settings the caller
/// did not resend (see [`crate::imap::Creds::preserving`]).
pub fn load_account(conn: &Connection, id: &str) -> Result<Option<Creds>> {
    let config: Option<String> = conn
        .query_row(
            "SELECT config FROM accounts WHERE id = ?1 AND engine = 'mail'",
            params![id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(config.as_deref().map(config_to_creds))
}

/// An account as every frontend receives it from `account.list`. Mail, RSS
/// and Local Folders accounts share it; the fields one kind has no use for are
/// left out (or null, for the ones mail accounts may leave unset). Its
/// TypeScript, Kotlin and Go twins are generated from it
/// (scripts/protocol/generate.ts).
#[derive(Clone, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Account {
    pub id: String,
    pub email: String,
    pub display_name: String,
    /// The From name; empty uses `display_name`.
    pub sender_name: String,
    pub avatar_url: String,
    pub provider: String,
    /// `meron_mail` for a mail account.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    /// `password`, `gmail_oauth`, `outlook_oauth`, `rss` or `local`.
    pub auth_type: String,
    /// The IMAP/SMTP login, which is not always the address: editors that
    /// resend the account must keep it rather than assume the address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    pub imap_host: String,
    pub imap_port: u16,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub tls: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub starttls: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smtp_tls: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smtp_starttls: Option<bool>,
    /// Whether remote (URL-based) images in its messages load.
    pub load_remote_images: bool,
    /// Whether its inbox folds into the unified inbox.
    pub included_in_unified: bool,
    /// Whether its new-mail notifications are suppressed.
    pub muted: bool,
    /// Whether automatic checking for new messages is paused.
    pub paused: bool,
    /// Whether conversations prefer a message's original HTML.
    pub conversation_html: bool,
    /// Whether Meron uploads a Sent copy after sending; null uses the
    /// provider's default.
    pub save_sent_copy: Option<bool>,
    /// Its conversation background; null uses Meron's default pattern.
    pub chat_wallpaper: Option<ChatWallpaper>,
    /// Its colour (`#rrggbb`), marking its rows in lists that mix accounts.
    pub color: Option<String>,
    /// Whether it was received from another device through device sync.
    pub from_sync: bool,
    pub sort_order: i64,
    /// How often an RSS account syncs, in minutes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rss_sync_interval_minutes: Option<u32>,
    /// How many articles each feed of an RSS account keeps unless it sets its
    /// own limit; 0 keeps all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rss_retention_limit: Option<u32>,
    /// The synced calendar its accepted invitations go in: empty for this
    /// device, null to follow the app-wide choice.
    pub invite_calendar: Option<String>,
    /// The Reply-To, Cc and Bcc its new mail starts with; null adds none.
    pub compose_defaults: Option<ComposeDefaults>,
    /// Send-as addresses besides `email`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<Alias>,
    /// Its signature override; null follows the app-wide signature.
    pub signature: Option<AccountSignature>,
    /// How it proxies its connections.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy: Option<crate::proxy::AccountProxy>,
    /// The server certificates it accepted, when they cannot be validated
    /// normally.
    pub cert_pin: Option<String>,
    pub smtp_cert_pin: Option<String>,
    /// Whether its stored password or token is missing, so it has to sign in
    /// again. Set by `account.list`, for mail accounts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs_reconnect: Option<bool>,
}

/// The answer to `account.list`.
#[derive(Clone, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AccountList {
    pub accounts: Vec<Account>,
}

/// All accounts (mail, RSS and Local Folders) for `account.list`, in their
/// sort order.
pub fn list_account_records(conn: &Connection) -> Result<Vec<Account>> {
    let mut stmt = conn.prepare(
        "SELECT a.id, a.engine, a.provider, a.email, a.display_name, a.avatar_url, a.config, a.prefs, a.sort_order, a.sender_name,
                sra.account IS NOT NULL AS from_sync
         FROM accounts a
         LEFT JOIN sync_received_accounts sra ON sra.account = a.id
         ORDER BY a.sort_order, a.display_name COLLATE NOCASE, a.id",
    )?;
    let rows = stmt.query_map([], |row| {
        let id: String = row.get(0)?;
        let engine: String = row.get(1)?;
        let provider: String = row.get(2)?;
        let email: String = row.get(3)?;
        let display_name: String = row.get(4)?;
        let avatar_url: String = row.get(5)?;
        let config: String = row.get(6)?;
        let prefs: String = row.get(7)?;
        let sort_order: i64 = row.get(8)?;
        let sender_name: String = row.get(9)?;
        let from_sync: bool = row.get(10)?;
        Ok((
            id,
            engine,
            provider,
            email,
            display_name,
            avatar_url,
            config,
            prefs,
            sort_order,
            sender_name,
            from_sync,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (
            id,
            engine,
            provider,
            email,
            display_name,
            avatar_url,
            config,
            prefs,
            sort_order,
            sender_name,
            from_sync,
        ) = row?;
        // Defaults resolved here (by engine) until the user sets an explicit value:
        // RSS images are content (on), email images are a tracking vector (off).
        let p = AccountPrefs::parse(&prefs);
        let common = Account {
            id: id.clone(),
            email: String::new(),
            display_name,
            sender_name: String::new(),
            avatar_url,
            provider: String::new(),
            engine: None,
            auth_type: String::new(),
            username: None,
            imap_host: String::new(),
            imap_port: 0,
            smtp_host: String::new(),
            smtp_port: 0,
            tls: false,
            starttls: None,
            smtp_tls: None,
            smtp_starttls: None,
            load_remote_images: p.images_enabled(&engine),
            included_in_unified: p.in_unified(),
            muted: p.is_muted(),
            paused: p.is_paused(),
            conversation_html: p.conversation_html(),
            save_sent_copy: p.save_sent_copy(),
            chat_wallpaper: p.chat_wallpaper.clone(),
            color: p.color.as_deref().and_then(normalize_account_color),
            from_sync,
            sort_order,
            rss_sync_interval_minutes: None,
            rss_retention_limit: None,
            invite_calendar: None,
            compose_defaults: None,
            aliases: Vec::new(),
            signature: None,
            proxy: None,
            cert_pin: None,
            smtp_cert_pin: None,
            needs_reconnect: None,
        };
        out.push(match engine.as_str() {
            "local" => Account {
                provider: "local".to_string(),
                auth_type: "local".to_string(),
                // Local folders have no inbox to merge into the unified view.
                included_in_unified: false,
                muted: false,
                paused: false,
                save_sent_copy: Some(false),
                from_sync: false,
                ..common
            },
            "rss" => Account {
                email: format!("{id}.local"),
                sender_name,
                provider: "rss".to_string(),
                auth_type: "rss".to_string(),
                // The setters keep both within u32.
                rss_sync_interval_minutes: Some(
                    u32::try_from(p.rss_sync_interval_minutes()).unwrap_or(u32::MAX),
                ),
                rss_retention_limit: Some(
                    u32::try_from(p.rss_retention_limit.unwrap_or(0)).unwrap_or(u32::MAX),
                ),
                ..common
            },
            _ => {
                let c = config_to_creds(&config);
                Account {
                    email: if email.is_empty() {
                        c.user.clone()
                    } else {
                        email
                    },
                    sender_name,
                    provider,
                    engine: Some("meron_mail".to_string()),
                    auth_type: c.auth_type,
                    username: Some(c.user),
                    imap_host: c.host,
                    imap_port: c.port,
                    smtp_host: c.smtp_host,
                    smtp_port: c.smtp_port,
                    tls: c.tls,
                    starttls: Some(c.starttls),
                    smtp_tls: Some(c.smtp_tls),
                    smtp_starttls: Some(c.smtp_starttls),
                    invite_calendar: p.invite_calendar.clone(),
                    compose_defaults: p.compose_defaults.clone(),
                    aliases: p.aliases(),
                    signature: p.signature.clone(),
                    proxy: Some(c.proxy.to_wire()),
                    cert_pin: c.cert_pin,
                    smtp_cert_pin: c.smtp_cert_pin,
                    ..common
                }
            }
        });
    }
    Ok(out)
}

/// [`list_account_records`] as JSON, for the callers that read a field or two.
pub fn list_accounts(conn: &Connection) -> Result<Vec<serde_json::Value>> {
    Ok(list_account_records(conn)?
        .into_iter()
        .map(|account| serde_json::to_value(account).unwrap_or_default())
        .collect())
}

pub fn reorder_accounts(conn: &Connection, ids: &[String]) -> Result<()> {
    let mut stmt = conn.prepare("UPDATE accounts SET sort_order = ?1 WHERE id = ?2")?;
    for (index, id) in ids.iter().enumerate() {
        stmt.execute(params![index as i64, id])?;
    }
    Ok(())
}

/// A sender address as the allowlist stores and compares it: trimmed, unwrapped
/// from any `Name <addr>` form, lowercased.
pub fn normalize_sender(addr: &str) -> String {
    let addr = addr.trim();
    let addr = match (addr.rfind('<'), addr.rfind('>')) {
        (Some(open), Some(close)) if close > open => &addr[open + 1..close],
        _ => addr,
    };
    addr.trim().to_ascii_lowercase()
}

/// The effective remote-content rule for reading an account: its own toggle
/// plus the app-wide sender allowlist. Resolved once per read so baking a whole
/// thread needs a single database round trip.
#[derive(Debug, Default, Clone)]
pub struct RemoteImagePolicy {
    /// The account-wide "load remote images" toggle.
    pub all: bool,
    /// App-wide allowed senders, normalized by [`normalize_sender`].
    pub senders: Vec<String>,
}

impl RemoteImagePolicy {
    /// Whether a message from `from_addr` may load its remote content.
    pub fn allows(&self, from_addr: &str) -> bool {
        self.all || {
            let addr = normalize_sender(from_addr);
            !addr.is_empty() && self.senders.contains(&addr)
        }
    }
}

/// The resolved remote-content policy for an account: its own toggle plus the
/// app-wide allowlist. Unknown accounts deny, but still carry the allowlist.
pub fn remote_image_policy(conn: &Connection, id: &str) -> Result<RemoteImagePolicy> {
    Ok(RemoteImagePolicy {
        all: load_remote_images(conn, id)?,
        senders: super::remote_image_senders(conn)?,
    })
}

/// The resolved "load remote images" preference for an account: the stored
/// explicit value, or the engine default (RSS on, mail off) when unset. Unknown
/// accounts return false.
pub fn load_remote_images(conn: &Connection, id: &str) -> Result<bool> {
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT engine, prefs FROM accounts WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(match row {
        Some((engine, prefs)) => AccountPrefs::parse(&prefs).images_enabled(&engine),
        None => false,
    })
}

/// Friendly display name for an account in user-facing notifications: its email
/// address, else its display name, else the bare id for an account row that is
/// missing or carries neither (RSS accounts have no email, so they show their
/// display name).
pub fn account_label(conn: &Connection, id: &str) -> String {
    conn.query_row(
        "SELECT display_name, email FROM accounts WHERE id = ?1",
        params![id],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )
    .ok()
    .and_then(|(display_name, email)| {
        let email = email.trim();
        if !email.is_empty() {
            return Some(email.to_string());
        }
        let display_name = display_name.trim();
        if !display_name.is_empty() {
            return Some(display_name.to_string());
        }
        None
    })
    .unwrap_or_else(|| id.to_string())
}

/// Whether desktop notifications are suppressed for an account (default false).
/// Unknown accounts return false.
pub fn account_muted(conn: &Connection, id: &str) -> Result<bool> {
    Ok(account_prefs(conn, id)?
        .map(|p| p.is_muted())
        .unwrap_or(false))
}

/// Whether automatic mail/feed checking is paused for an account (default false).
/// Unknown accounts return false.
pub fn account_paused(conn: &Connection, id: &str) -> Result<bool> {
    Ok(account_prefs(conn, id)?
        .map(|p| p.is_paused())
        .unwrap_or(false))
}

/// How often a feed account's feeds are checked, in seconds.
pub fn rss_sync_interval_secs(conn: &Connection, id: &str) -> Result<i64> {
    let minutes = account_prefs(conn, id)?.map_or(DEFAULT_RSS_SYNC_INTERVAL_MINUTES, |p| {
        p.rss_sync_interval_minutes()
    });
    Ok(i64::try_from(minutes.clamp(5, 1440))? * 60)
}

/// The calendar an account files accepted invitations in: `Some("")` for
/// this device, `None` to follow the app-wide choice.
pub fn invite_calendar_pref(conn: &Connection, id: &str) -> Result<Option<String>> {
    Ok(account_prefs(conn, id)?.and_then(|p| p.invite_calendar))
}

/// The `value` of an `account.setInviteCalendar`: a calendar id, `""` for this
/// device, or null (`None`) to follow the app-wide choice.
pub fn invite_calendar_value(params: &Value) -> Result<Option<Value>, String> {
    match params.get("value") {
        Some(Value::String(id)) => Ok(Some(json!(id.trim()))),
        Some(Value::Null) | None => Ok(None),
        _ => Err("value must be a calendar id, \"\", or null".to_string()),
    }
}

/// Explicit Sent-copy override for an account. None means use provider default.
pub fn save_sent_copy_pref(conn: &Connection, id: &str) -> Result<Option<bool>> {
    Ok(account_prefs(conn, id)?.and_then(|p| p.save_sent_copy()))
}

/// The parsed `prefs` for an account, or None if the account row is missing.
fn account_prefs(conn: &Connection, id: &str) -> Result<Option<AccountPrefs>> {
    let prefs: Option<String> = conn
        .query_row(
            "SELECT prefs FROM accounts WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(prefs.map(|p| AccountPrefs::parse(&p)))
}

/// The engine ('mail' | 'rss') backing an account, if it exists. Lets the
/// dispatcher route generic message/folder calls to the right code path.
pub fn account_engine(conn: &Connection, id: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT engine FROM accounts WHERE id = ?1",
            params![id],
            |row| row.get::<_, String>(0),
        )
        .optional()?)
}
