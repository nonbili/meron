//! Settings (`app.prefsGet`, `app.prefsSet`): the app's preferences, kept in
//! the store's `settings` table.

use serde_json::{Value, json};
use std::sync::Arc;

use super::{AppPrefsGetParams, AppPrefsSetParams, CommandHost, parse};
use crate::engine::Engine;
use crate::{proxy, store};

/// Ordering state for `app.prefsSet`: the client session whose writes count, and
/// the highest sequence that session has applied per settings key.
#[derive(Default)]
pub(crate) struct PrefWriteOrder {
    /// The session allowed to write, set by [`activate_pref_session`]. Empty
    /// until a client identifies itself (mobile never does).
    active: String,
    /// Highest applied sequence per settings key, within `active`.
    seq: std::collections::HashMap<String, u64>,
}

pub(crate) static PREF_WRITES: std::sync::LazyLock<std::sync::Mutex<PrefWriteOrder>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(PrefWriteOrder::default()));

/// Make `session` the one whose `app.prefsSet` writes are applied, retiring the
/// previous one and its sequences. Driven by `app.prefsGet`, which a client
/// issues once as it boots — including after a WebView reload, which restarts
/// its counters while this process keeps running.
///
/// The caller is the stdin read loop, so activations happen in the order the
/// requests arrived rather than in whatever order their tasks get scheduled: a
/// boot read that was already on the wire cannot retire the session that booted
/// after it.
pub fn activate_pref_session(session: &str) {
    if session.is_empty() {
        return;
    }
    let mut order = PREF_WRITES.lock().unwrap();
    if order.active == session {
        return;
    }
    order.active = session.to_string();
    order.seq.clear();
}

/// Whether an `app.prefsSet` write is still the newest for its key. Unstamped
/// writes (mobile, older clients) always apply. A stamped one applies only if it
/// comes from the active session — a straggler from the session before a reload
/// is dropped rather than overwriting what replaced it — and is newer than the
/// last sequence applied to that key.
///
/// Pairs with [`record_pref_write`], which the caller runs only once the write
/// has actually persisted, holding `order` (and the database lock) across both
/// so acceptance, the write, and the record are one ordering step.
pub(crate) fn pref_write_is_current(
    order: &PrefWriteOrder,
    key: &str,
    seq: Option<u64>,
    session: &str,
) -> bool {
    let Some(seq) = seq else { return true };
    // A client that stamps writes without ever announcing itself (an older
    // build) still gets per-key ordering: the first one seen holds authority.
    if !order.active.is_empty() && order.active != session {
        return false;
    }
    !matches!(order.seq.get(key), Some(last) if *last >= seq)
}

/// Record a write that persisted, so later stragglers for that key are dropped.
/// A write that failed is never recorded: retrying it must not look stale, since
/// its value never reached the database.
pub(crate) fn record_pref_write(
    order: &mut PrefWriteOrder,
    key: &str,
    seq: Option<u64>,
    session: &str,
) {
    let Some(seq) = seq else { return };
    if order.active != session {
        order.active = session.to_string();
        order.seq.clear();
    }
    order.seq.insert(key.to_string(), seq);
}

/// What a write is ordered by: its key in its session. Where several
/// frontends share the core (a user's browser tabs on one worker), each
/// session's writes are ordered on their own, so none retires another's as a
/// reload does on the desktop.
fn write_order<'a>(key: &str, session: &'a str, many_frontends: bool) -> (String, &'a str) {
    if many_frontends {
        (format!("{session}\n{key}"), "")
    } else {
        (key.to_string(), session)
    }
}

/// Answer one settings command.
pub(super) fn dispatch(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    command: &str,
    p: &Value,
) -> anyhow::Result<Value> {
    match command {
        "app.prefsGet" => get(engine, host, parse(command, p)?),
        "app.prefsSet" => set(engine, host, parse(command, p)?),
        other => Err(anyhow::anyhow!("unknown command: {other}")),
    }
}

/// The settings `keys` name. Where both apps share the store (a server's),
/// each half asked for of a desktop and mobile pair whose other half alone
/// is set (restored from a backup, say) gets it first.
pub(super) fn get(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    p: AppPrefsGetParams,
) -> anyhow::Result<Value> {
    let db = engine.db.lock().unwrap();
    if host.serves_many_frontends() {
        crate::sync::fill_paired_settings(&db, Some(&p.keys))?;
    }
    let prefs = store::settings_get(&db, &p.keys)?;
    Ok(json!({ "prefs": prefs }))
}

/// Write one setting.
pub(super) fn set(
    engine: &Arc<Engine>,
    host: &dyn CommandHost,
    p: AppPrefsSetParams,
) -> anyhow::Result<Value> {
    let AppPrefsSetParams {
        key,
        value,
        seq,
        session,
        ..
    } = p;
    // Each request runs on its own task, so two writes to one key can
    // reach here out of order. A client that stamps its writes with a
    // rising `seq` per key gets last-writer-wins instead: a straggler
    // carrying an older stamp is dropped rather than resurrecting the
    // value the user just replaced.
    let seq = seq.and_then(|seq| u64::try_from(seq).ok());
    let (ordered, session) = write_order(&key, &session, host.serves_many_frontends());
    let paired;
    {
        // Both locks span the write, so a straggler that passed the
        // stamp check cannot slip its value in after the newer one's,
        // and a write that fails leaves the stamps as they were.
        let db = engine.db.lock().unwrap();
        let mut order = PREF_WRITES.lock().unwrap();
        if !pref_write_is_current(&order, &ordered, seq, session) {
            return Ok(json!({ "ok": true, "stale": true }));
        }
        // Both apps read a server's store, each in its own spelling of a
        // setting they share: written in both, or neither. A value the other
        // app's spelling can't hold is refused, not left to tell them apart.
        let other = match crate::sync::paired_key(&key) {
            Some(other) if host.serves_many_frontends() => {
                let existing = store::settings_get(&db, &[other.to_string()])?;
                Some(
                    crate::sync::paired_setting(&key, value.clone(), existing.get(other))
                        .ok_or_else(|| {
                            anyhow::anyhow!("{key}: not a value the other app can read")
                        })?,
                )
            }
            _ => None,
        };
        let tx = db.unchecked_transaction()?;
        store::setting_set(&tx, &key, &value)?;
        if let Some((other, converted)) = &other {
            store::setting_set(&tx, other, converted)?;
        }
        tx.commit()?;
        paired = other.map(|(other, _)| other);
        record_pref_write(&mut order, &ordered, seq, session);
        // The proxy lives in a process-global slot that socket code
        // reads without a DB handle, so republish it as soon as it
        // changes — inside this section, or a straggler could publish
        // its value after the newer one and leave new connections
        // using a proxy the database no longer holds.
        if key == proxy::SETTING_KEY {
            proxy::set_global(proxy::parse_global(&value));
        }
    }
    // Tasks sync rests while Tasks is off: catch up when it is back.
    if (key == "tasks_enabled" || paired == Some("tasks_enabled")) && value == Value::Bool(true) {
        host.sync_google_tasks();
        host.sync_calendars(None);
    }
    // Named for the gateway, which tells the user's other devices of both.
    Ok(match paired {
        Some(other) => json!({ "ok": true, "paired": other }),
        None => json!({ "ok": true }),
    })
}

#[cfg(test)]
mod tests {
    use super::{
        PREF_WRITES, PrefWriteOrder, activate_pref_session, pref_write_is_current,
        record_pref_write, write_order,
    };

    /// One write, as the handler does it: check, "persist", record. `stored`
    /// says whether the database write succeeded.
    fn write_pref(key: &str, seq: Option<u64>, session: &str, stored: bool) -> bool {
        let mut order = PREF_WRITES.lock().unwrap();
        if !pref_write_is_current(&order, key, seq, session) {
            return false;
        }
        if stored {
            record_pref_write(&mut order, key, seq, session);
        }
        true
    }

    fn apply_pref(key: &str, seq: Option<u64>, session: &str) -> bool {
        write_pref(key, seq, session, true)
    }

    /// Browser tabs sharing a worker: each tab's stamped writes stay in
    /// order, and no tab's makes another's look stale.
    #[test]
    fn tabs_sharing_a_core_keep_their_own_order() {
        let mut order = PrefWriteOrder::default();
        let mut write = |session: &str, seq: u64| {
            let (key, session) = write_order("theme_id", session, true);
            if !pref_write_is_current(&order, &key, Some(seq), session) {
                return false;
            }
            record_pref_write(&mut order, &key, Some(seq), session);
            true
        };
        assert!(write("tab-a", 5));
        assert!(write("tab-b", 1));
        assert!(!write("tab-a", 4));
        assert!(write("tab-a", 6));
        assert!(write("tab-b", 2));
        assert!(!write("tab-b", 2));
    }

    #[test]
    fn pref_writes_are_ordered_per_session_and_key() {
        // One process-global ordering state, so this covers it in one test.
        activate_pref_session("s1");

        // Two writes to one key, applied in the order the client stamped them.
        assert!(apply_pref("remote_image_senders", Some(1), "s1"));
        assert!(apply_pref("remote_image_senders", Some(2), "s1"));
        // The straggler carrying the older stamp must not resurrect its value,
        // and a repeat of the newest stamp is not a newer write either.
        assert!(!apply_pref("remote_image_senders", Some(1), "s1"));
        assert!(!apply_pref("remote_image_senders", Some(2), "s1"));

        // Stamps are per key: another key starts its own comparison.
        assert!(apply_pref("signature", Some(1), "s1"));

        // Clients that do not stamp their writes (mobile) keep working.
        assert!(apply_pref("remote_image_senders", None, ""));
        assert!(apply_pref("theme_id", None, ""));

        // A WebView reload restarts the client's counters while this process
        // keeps running; its boot read retires the old session, so its writes
        // persist even though they start from 1 again.
        activate_pref_session("s2");
        assert!(apply_pref("remote_image_senders", Some(1), "s2"));
        assert!(apply_pref("remote_image_senders", Some(2), "s2"));
        // Ordering still holds inside the new session.
        assert!(!apply_pref("remote_image_senders", Some(1), "s2"));

        // old -> new -> old: a request left over from before the reload cannot
        // take authority back and overwrite what the live session wrote.
        assert!(!apply_pref("remote_image_senders", Some(3), "s1"));
        assert!(!apply_pref("theme_id", Some(1), "s1"));
        // Re-announcing the session already in charge keeps its sequences.
        activate_pref_session("s2");
        assert!(!apply_pref("remote_image_senders", Some(2), "s2"));
        assert!(apply_pref("remote_image_senders", Some(3), "s2"));

        // A write the database rejected records nothing, so retrying the same
        // request stores the value rather than being dropped as a straggler.
        assert!(write_pref("signature", Some(9), "s2", false));
        assert!(apply_pref("signature", Some(9), "s2"));
        assert!(!apply_pref("signature", Some(9), "s2"));
    }
}
