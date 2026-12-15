//! An account's settings: `account.setName`, `account.setColor`, the
//! toggles, the signature, the aliases, the feed schedule, and the order of
//! the accounts, and pausing automatic checking.

use serde_json::{Value, json};
use std::sync::Arc;

use crate::engine::Engine;
use crate::store;

use super::{CommandHost, bool_param, str_param};

/// Change one setting of the account the request names (`id`, or
/// `account_id`); `account.reorder` sorts all of them instead.
pub(super) async fn dispatch(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    command: &str,
    p: &Value,
) -> anyhow::Result<Value> {
    if command == "account.reorder" {
        let ids = super::req_str_array(p, "accounts")?;
        store::reorder_accounts(&engine.db.lock().unwrap(), &ids)?;
        return Ok(json!({ "ok": true }));
    }
    let id = match str_param(p, "id") {
        "" => str_param(p, "account_id"),
        id => id,
    };
    if id.is_empty() {
        anyhow::bail!("account id required");
    }
    match command {
        // The toggles. Anything but true turns one off.
        "account.setImages" => {
            store::set_load_remote_images(&engine.db.lock().unwrap(), id, bool_param(p, "enabled"))?
        }
        "account.setConversationHtml" => set_toggle(engine, id, "conversation_html", p)?,
        // Whether the account folds into the unified inbox.
        "account.setUnified" => set_toggle(engine, id, "included_in_unified", p)?,
        // Whether its new mail raises a notification; the watcher still runs.
        "account.setMuted" => set_toggle(engine, id, "muted", p)?,
        // Pause automatic checking (anything but true resumes it). A paused
        // account's watchers stop and it holds no connections; resuming a
        // mail account has the host start its watchers again.
        "account.setPaused" => {
            let paused = bool_param(p, "enabled");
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
            store::set_account_color(&engine.db.lock().unwrap(), id, Some(str_param(p, "color")))?
        }
        "account.setName" => set_column(engine, id, "display_name", str_param(p, "name"))?,
        "account.setSenderName" => set_column(engine, id, "sender_name", str_param(p, "name"))?,
        // Its own signature, or none (anything but an object) to follow the
        // app-wide one, keeping any named signatures it has.
        "account.setSignature" => {
            let signature = p.get("signature").filter(|value| value.is_object());
            store::set_account_signature(&engine.db.lock().unwrap(), id, signature)
                .map_err(anyhow::Error::msg)?
        }
        // Whether a sent message's copy goes to Sent: true, false, or null for
        // the provider's default.
        "account.setSaveSentCopy" => {
            let value = match p.get("value") {
                None | Some(Value::Null) => None,
                Some(Value::Bool(enabled)) => Some(json!(enabled)),
                Some(_) => anyhow::bail!("value must be true, false, or null"),
            };
            store::set_account_pref_json(&engine.db.lock().unwrap(), id, "save_sent_copy", value)?
        }
        // The calendar its accepted invitations go in: a synced calendar's id,
        // "" for this device, or null to follow the app-wide choice.
        "account.setInviteCalendar" => {
            let value = store::invite_calendar_value(p).map_err(anyhow::Error::msg)?;
            store::set_account_pref_json(&engine.db.lock().unwrap(), id, "invite_calendar", value)?
        }
        "account.setChatWallpaper" => {
            let wallpaper = chat_wallpaper(p.get("wallpaper"))?;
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
            let aliases: Vec<store::Alias> = p
                .get("aliases")
                .and_then(|value| serde_json::from_value(value.clone()).ok())
                .unwrap_or_default();
            let db = engine.db.lock().unwrap();
            for key in store::replace_account_aliases(&db, id, aliases)? {
                if let Err(err) = engine.host.delete_secret(&db, &key) {
                    eprintln!("meron-core: couldn't forget an alias's SMTP password: {err:#}");
                }
            }
        }
        // How often a feed account fetches, in minutes, kept between five
        // minutes and a day.
        "account.setRSSSyncInterval" => {
            let minutes = number_param(p, "minutes")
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
            let limit = number_param(p, "limit")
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

/// A whole number of a number parameter, its fraction dropped.
fn number_param(p: &Value, key: &str) -> Option<f64> {
    p.get(key).and_then(Value::as_f64).map(f64::trunc)
}

fn set_toggle(engine: &Engine, id: &str, key: &str, p: &Value) -> anyhow::Result<()> {
    store::set_account_pref(
        &engine.db.lock().unwrap(),
        id,
        key,
        bool_param(p, "enabled"),
    )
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
fn chat_wallpaper(value: Option<&Value>) -> anyhow::Result<Option<Value>> {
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
