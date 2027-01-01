//! An account's settings: `account.setName`, `account.setColor`, the
//! toggles, the signature, the aliases, the feed schedule, and the order of
//! the accounts, and pausing automatic checking.

use serde_json::{Value, json};
use std::sync::Arc;

use crate::engine::Engine;
use crate::store;

use super::{
    AccountReorderParams, AccountSetAliasesParams, AccountSetChatWallpaperParams,
    AccountSetColorParams, AccountSetComposeDefaultsParams, AccountSetInviteCalendarParams,
    AccountSetNameParams, AccountSetRssRetentionParams, AccountSetRssSyncIntervalParams,
    AccountSetSaveSentCopyParams, AccountSetSignatureParams, AccountToggleParams, CommandHost,
    parse,
};

/// Change one setting of the account the request names (`id`, or
/// `account_id`); `account.reorder` sorts all of them instead.
pub(super) async fn dispatch(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    command: &str,
    p: &Value,
) -> anyhow::Result<Value> {
    if command == "account.reorder" {
        let p: AccountReorderParams = parse(command, p)?;
        store::reorder_accounts(&engine.db.lock().unwrap(), &p.accounts)?;
        return Ok(json!({ "ok": true }));
    }
    // The account is checked first, as it always was.
    let id = account(&parse::<AccountSetNameParams>(command, p)?)?;
    let id = id.as_str();
    match command {
        // The toggles. Anything but true turns one off.
        "account.setImages" => {
            let p: AccountToggleParams = parse(command, p)?;
            store::set_load_remote_images(&engine.db.lock().unwrap(), id, p.enabled)?
        }
        "account.setConversationHtml" => set_toggle(engine, id, "conversation_html", command, p)?,
        // Whether the account folds into the unified inbox.
        "account.setUnified" => set_toggle(engine, id, "included_in_unified", command, p)?,
        // Whether its new mail raises a notification; the watcher still runs.
        "account.setMuted" => set_toggle(engine, id, "muted", command, p)?,
        // Pause automatic checking (anything but true resumes it). A paused
        // account's watchers stop and it holds no connections; resuming a
        // mail account has the host start its watchers again.
        "account.setPaused" => {
            let paused = parse::<AccountToggleParams>(command, p)?.enabled;
            let feeds = {
                let db = engine.db.lock().unwrap();
                store::set_account_pref(&db, id, "paused", paused)?;
                store::account_engine(&db, id)?.as_deref() == Some("rss")
            };
            if paused {
                engine.pause_signal.notify_waiters();
                engine.clear_pool(id);
            } else if !feeds {
                host.account_resumed(id);
            }
        }
        // A `#rrggbb` colour for its rows in mixed lists, or none.
        "account.setColor" => {
            let p: AccountSetColorParams = parse(command, p)?;
            store::set_account_color(&engine.db.lock().unwrap(), id, Some(&p.color))?
        }
        "account.setName" => {
            let p: AccountSetNameParams = parse(command, p)?;
            set_column(engine, id, "display_name", &p.name)?
        }
        "account.setSenderName" => {
            let p: AccountSetNameParams = parse(command, p)?;
            set_column(engine, id, "sender_name", &p.name)?
        }
        // Its own signature, or none (anything but an object) to follow the
        // app-wide one, keeping any named signatures it has.
        "account.setSignature" => {
            let p: AccountSetSignatureParams = parse(command, p)?;
            let signature = Some(&p.signature).filter(|value| value.is_object());
            store::set_account_signature(&engine.db.lock().unwrap(), id, signature)
                .map_err(anyhow::Error::msg)?
        }
        // Whether a sent message's copy goes to Sent: true, false, or null for
        // the provider's default.
        "account.setSaveSentCopy" => {
            let p: AccountSetSaveSentCopyParams = parse(command, p)?;
            let value = p.value.map(|enabled| json!(enabled));
            store::set_account_pref_json(&engine.db.lock().unwrap(), id, "save_sent_copy", value)?
        }
        // The calendar its accepted invitations go in: a synced calendar's id,
        // "" for this device, or null to follow the app-wide choice.
        "account.setInviteCalendar" => {
            let p: AccountSetInviteCalendarParams = parse(command, p)?;
            let value = p.value.map(|calendar| json!(calendar.trim()));
            store::set_account_pref_json(&engine.db.lock().unwrap(), id, "invite_calendar", value)?
        }
        // The From, Reply-To, Cc and Bcc its new mail starts with, all at once.
        "account.setComposeDefaults" => {
            let p: AccountSetComposeDefaultsParams = parse(command, p)?;
            store::set_account_compose_defaults(
                &engine.db.lock().unwrap(),
                id,
                &store::ComposeDefaults {
                    from: p.from,
                    reply_to: p.reply_to,
                    cc: p.cc,
                    bcc: p.bcc,
                },
            )?
        }
        "account.setChatWallpaper" => {
            let p: AccountSetChatWallpaperParams = parse(command, p)?;
            let wallpaper = chat_wallpaper(Some(&p.wallpaper))?;
            store::set_account_pref_json(
                &engine.db.lock().unwrap(),
                id,
                "chat_wallpaper",
                wallpaper,
            )?
        }
        // Its send-as aliases, the whole list: trimmed, blank addresses
        // dropped, one of each. An alias that goes takes its own SMTP
        // server's password with it.
        "account.setAliases" => {
            let p: AccountSetAliasesParams = parse(command, p)?;
            let db = engine.db.lock().unwrap();
            for key in store::replace_account_aliases(&db, id, p.aliases)? {
                if let Err(err) = engine.host.delete_secret(&db, &key) {
                    crate::elog!("meron-core: couldn't forget an alias's SMTP password: {err:#}");
                }
            }
        }
        // How often a feed account fetches, in minutes, kept between five
        // minutes and a day.
        "account.setRSSSyncInterval" => {
            let p: AccountSetRssSyncIntervalParams = parse(command, p)?;
            let minutes = p
                .minutes
                .map(f64::trunc)
                .ok_or_else(|| anyhow::anyhow!("minutes required"))?
                .clamp(5.0, 1440.0) as u64;
            store::set_account_pref_u64(
                &engine.db.lock().unwrap(),
                id,
                "rss_sync_interval_minutes",
                minutes,
            )?;
            return Ok(json!({ "ok": true, "minutes": minutes }));
        }
        // How many articles its feeds keep unless they set their own (0 keeps
        // all), applied at once: says how many that removed.
        "account.setRSSRetention" => {
            let p: AccountSetRssRetentionParams = parse(command, p)?;
            let limit = p
                .limit
                .map(f64::trunc)
                .filter(|limit| *limit >= 0.0)
                .ok_or_else(|| anyhow::anyhow!("limit required"))?
                .min(f64::from(u32::MAX)) as u32;
            let removed = crate::rss::set_account_retention(&engine.db.lock().unwrap(), id, limit)?;
            return Ok(json!({ "ok": true, "limit": limit, "removed": removed }));
        }
        other => anyhow::bail!("unknown command: {other}"),
    }
    Ok(json!({ "ok": true }))
}

/// The account a request names, by `id` or `account_id`.
fn account(p: &AccountSetNameParams) -> anyhow::Result<String> {
    let id = if p.id.is_empty() {
        &p.account_id
    } else {
        &p.id
    };
    if id.is_empty() {
        anyhow::bail!("account id required");
    }
    Ok(id.clone())
}

fn set_toggle(
    engine: &Engine,
    id: &str,
    key: &str,
    command: &str,
    p: &Value,
) -> anyhow::Result<()> {
    let p: AccountToggleParams = parse(command, p)?;
    store::set_account_pref(&engine.db.lock().unwrap(), id, key, p.enabled)
}

/// Set a name of the account, trimmed.
fn set_column(engine: &Engine, id: &str, column: &str, value: &str) -> anyhow::Result<()> {
    engine.db.lock().unwrap().execute(
        &format!(
            "UPDATE accounts SET {column} = ?1, updated_at = strftime('%s', 'now') WHERE id = ?2"
        ),
        rusqlite::params![value.trim(), id],
    )?;
    Ok(())
}

/// The chat wallpaper to keep: a preset by its id, a picture the desktop
/// bridge saved under `/media/wallpapers/`, or none.
pub(super) fn chat_wallpaper(value: Option<&Value>) -> anyhow::Result<Option<Value>> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let obj = value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("wallpaper must be an object"))?;
    let text = |key: &str| obj.get(key).and_then(Value::as_str).unwrap_or_default();
    match text("kind") {
        "preset" => {
            let preset_id = text("presetId").trim();
            if preset_id.is_empty() {
                anyhow::bail!("preset wallpaper requires presetId");
            }
            Ok(Some(json!({ "kind": "preset", "presetId": preset_id })))
        }
        "custom" => {
            let url = text("url").trim();
            if !url.starts_with("/media/wallpapers/") {
                anyhow::bail!("custom wallpaper URL must be a Meron wallpaper");
            }
            Ok(Some(json!({ "kind": "custom", "url": url })))
        }
        _ => anyhow::bail!("unknown wallpaper kind"),
    }
}
