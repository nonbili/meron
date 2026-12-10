//! One sync of a CalDAV account: send what was changed here, then take in
//! what changed on the server.
//!
//! Local edits go first so a sync never fetches over an edit not yet sent.
//! When both sides changed the same event the server wins: the edit here is
//! dropped and the server's version fetched. That loses the local edit, but
//! never the server's, which other devices may already show.
//!
//! The store is locked only between network calls, never across one: a sync
//! can take minutes on a slow server and the UI reads the same tables. So
//! whatever a request's answer is applied to is read again afterwards — the
//! user may have edited, deleted or undone a deletion meanwhile — and a pull
//! lands only in a calendar that is still there and still shown.

use std::collections::{HashMap, HashSet};

use anyhow::{Result, anyhow, bail};
use rand::Rng as _;
use rusqlite::Connection;

use super::store::{self, CHANGED, CREATED, DELETED, DavCalendar, DavObject};
use super::{
    AuthFailed, Calendar, Client, Entry, PreconditionFailed, RateLimited, SyncTokenInvalid,
    UidConflict, Written, ics, todo,
};
use crate::store as db;

/// Somewhere to run a closure against the store: the sidecar's shared
/// connection behind its mutex, or a connection mobile opened for the sync.
pub trait Db {
    fn with<R>(&self, f: impl FnOnce(&Connection) -> Result<R>) -> Result<R>;
}

impl Db for std::sync::Mutex<Connection> {
    fn with<R>(&self, f: impl FnOnce(&Connection) -> Result<R>) -> Result<R> {
        let conn = self.lock().map_err(|_| anyhow!("store lock poisoned"))?;
        f(&conn)
    }
}

impl Db for Connection {
    fn with<R>(&self, f: impl FnOnce(&Connection) -> Result<R>) -> Result<R> {
        f(self)
    }
}

/// What a sync did, for the caller to decide whether to tell the UI.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    /// Local events added, changed or removed from server data.
    pub pulled: usize,
    /// Local edits sent.
    pub pushed: usize,
    /// Why some or all of the sync failed; empty when nothing did. What was
    /// pulled or pushed before the failure is counted all the same.
    pub error: String,
}

impl Report {
    fn add(&mut self, other: Report) {
        self.pulled += other.pulled;
        self.pushed += other.pushed;
        if self.error.is_empty() {
            self.error = other.error;
        }
    }

    fn fail(&mut self, err: anyhow::Error) {
        if self.error.is_empty() {
            self.error = format!("{err:#}");
        }
    }
}

/// Sync every enabled calendar of `account`. Ordinary calendar failures do not
/// stop the others, but throttling stops the whole account. Record the error
/// on the account for the UI.
pub fn sync_account(db: &impl Db, client: &Client, account_id: &str) -> Report {
    let mut report = Report::default();
    let result = db
        .with(|conn| store::account(conn, account_id))
        .and_then(|account| account.ok_or_else(|| anyhow!("no such CalDAV account: {account_id}")));
    let account = match result {
        Ok(account) => account,
        Err(err) => {
            report.fail(err);
            return report;
        }
    };
    if let Some(error) = account.cooldown_error(db::now_unix()) {
        report.error = error;
        return report;
    }

    let mut retry_at = 0;
    let mut throttle_count = 0;
    if let Err(err) = sync_calendars(db, client, &account, &mut report) {
        if let Some(throttle) = err.downcast_ref::<RateLimited>() {
            throttle_count = account.throttle_count.saturating_add(1);
            let base = 30_i64 << (throttle_count - 1).min(5); // 30s to 16m
            let delay = (base + rand::thread_rng().gen_range(0..=base / 4))
                .max(throttle.retry_after.unwrap_or(0));
            retry_at = db::now_unix().saturating_add(delay);
            // The throttle takes priority over any earlier object error.
            report.error.clear();
        }
        report.fail(err);
    }
    if let Err(err) = db.with(|conn| {
        store::record_sync_with_retry(conn, account_id, &report.error, retry_at, throttle_count)
    }) {
        report.fail(err);
    }
    report
}

/// How long a calendar goes on sync tokens alone before every object is
/// listed and compared again.
const RELIST_AFTER_SECS: i64 = 24 * 60 * 60;

/// The kinds of local edit [`push`] sends in one pass.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    /// Creates and changes.
    Writes,
    /// Deletions whose move, if any, has landed.
    Deletions,
}

#[derive(Default)]
struct Pushed {
    sent: usize,
    /// Writes the server refused because its copy changed, which was
    /// fetched in their place.
    conflicts: usize,
    /// A throttle (stopping the pass), or the first ordinary object failure.
    error: Option<anyhow::Error>,
}

fn sync_calendars(
    db: &impl Db,
    client: &Client,
    account: &store::DavAccount,
    report: &mut Report,
) -> Result<()> {
    let account_id = &account.id;
    let mut listed = if account.google {
        let calendars = client.google_calendars()?;
        if account.google_calendar_list_disabled != calendars.is_none() {
            db.with(|conn| {
                store::set_google_calendar_list_disabled(conn, account_id, calendars.is_none())
            })?;
        }
        if let Some(calendars) = calendars {
            calendars
        } else {
            let primary = client.primary_calendar()?;
            if db
                .with(|conn| store::calendars(conn, account_id))?
                .iter()
                .any(|c| !super::same_google_collection_str(&c.url, &primary.url))
            {
                bail!(super::GOOGLE_CALENDAR_LIST_DISABLED);
            }
            vec![primary]
        }
    } else if account.home.is_empty() {
        let found = client.discover()?;
        db.with(|conn| {
            store::save_account(
                conn,
                &store::DavAccount {
                    home: found.home.clone(),
                    ..account.clone()
                },
            )
        })?;
        found.calendars
    } else {
        client.calendars(&account.home)?
    };
    let calendars = db.with(|conn| {
        // Removed meanwhile (the caller holds the account's sync guard, so
        // only before this sync began): nothing to bring back.
        if store::account(conn, account_id)?.is_none() {
            return Ok(None);
        }
        if account.google {
            // Keep existing IDs and settings when CalDAV and Calendar List
            // spell the same collection differently (for example @ vs %40).
            let known = store::calendars(conn, account_id)?;
            for remote in &mut listed {
                if let Some(calendar) = known
                    .iter()
                    .find(|c| super::same_google_collection_str(&c.url, &remote.url))
                {
                    remote.url.clone_from(&calendar.url);
                }
            }
        }
        let before = store::event_count(conn, account_id)?;
        let task_lists = todo::count(conn, account_id)?;
        let permissions: HashMap<_, _> = store::calendars(conn, account_id)?
            .into_iter()
            .filter(|c| c.syncs_tasks())
            .map(|c| (c.id, c.read_only))
            .collect();
        let calendars = store::reconcile_calendars(conn, account_id, &listed)?;
        report.pulled += task_lists.saturating_sub(todo::count(conn, account_id)?);
        for calendar in calendars.iter().filter(|c| c.syncs_tasks()) {
            let changed = todo::ensure_list(conn, calendar)?
                || permissions.get(&calendar.id) != Some(&calendar.read_only);
            report.pulled += usize::from(changed);
        }
        // A calendar gone from the server takes its events with it.
        report.pulled += before.saturating_sub(store::event_count(conn, account_id)?);
        Ok(Some(calendars))
    })?;
    let Some(calendars) = calendars else {
        return Ok(());
    };
    let tasks_on = db.with(crate::store::tasks_enabled)?;
    let synced: Vec<_> = calendars
        .iter()
        .filter(|c| syncs(c, tasks_on))
        .map(|c| Ok((c, client.for_calendar(&c.url)?)))
        .collect::<Result<_>>()?;

    // A move creates the event in its new calendar before deleting it from
    // the old, so a failed create never leaves it on neither. Creates go
    // first everywhere; a server that refuses one for its UID, still in the
    // old calendar, gets the deletion first and the create retried after.
    let mut uid_conflicts = HashSet::new();
    let mut needs_pull = HashSet::new();
    for pass in [Pass::Writes, Pass::Deletions] {
        for (calendar, client) in synced
            .iter()
            .filter(|(c, _)| !account.google || !c.read_only)
        {
            match push(db, client, calendar, pass, &mut uid_conflicts) {
                Ok(pushed) => {
                    report.pushed += pushed.sent;
                    // The server's copy replaced each refused edit here.
                    report.pulled += pushed.conflicts;
                    if pushed.conflicts > 0 || (account.google && pushed.sent > 0) {
                        needs_pull.insert(calendar.id.clone());
                    }
                    if let Some(err) = pushed.error {
                        if err.is::<RateLimited>() {
                            return Err(err);
                        }
                        report.fail(err.context(format!("calendar {}", calendar.name)));
                    }
                }
                Err(err) if err.is::<AuthFailed>() => return Err(err),
                Err(err) => report.fail(err.context(format!("calendar {}", calendar.name))),
            }
        }
    }
    for (calendar, client) in synced {
        let remote = listed.iter().find(|c| c.url == calendar.url);
        let needs_pull = needs_pull.contains(&calendar.id);
        let mut done = Report::default();
        let result = sync_calendar(
            db,
            &client,
            calendar,
            remote,
            needs_pull,
            account.google,
            &mut done,
        );
        report.add(done);
        match result {
            Ok(()) => {}
            // Neither an auth failure nor a throttle is calendar-specific.
            Err(err) if err.is::<AuthFailed>() || err.is::<RateLimited>() => return Err(err),
            Err(err) => report.fail(err.context(format!("calendar {}", calendar.name))),
        }
    }
    Ok(())
}

/// Whether a calendar takes part in a sync. Task lists rest while Tasks is
/// switched off; a calendar that also holds events still syncs for them.
pub(super) fn syncs(calendar: &store::DavCalendar, tasks_on: bool) -> bool {
    calendar.syncs_events() || (tasks_on && calendar.syncs_tasks())
}

// An empty sync token returns a full snapshot, so missing objects are deletions.
fn full_sync_changes(mut changes: super::Changes, known: &[DavObject]) -> super::Changes {
    let reported: HashSet<_> = changes
        .changed
        .iter()
        .map(|entry| entry.url.as_str())
        .chain(changes.removed.iter().map(String::as_str))
        .collect();
    let missing: Vec<_> = known
        .iter()
        .filter(|object| !reported.contains(object.url.as_str()))
        .map(|object| object.url.clone())
        .collect();
    changes.removed.extend(missing);
    changes
}

fn sync_calendar(
    db: &impl Db,
    client: &Client,
    calendar: &DavCalendar,
    remote: Option<&Calendar>,
    needs_pull: bool,
    google: bool,
    report: &mut Report,
) -> Result<()> {
    // What is still pending: creates refused for a UID until its deletion
    // went, and anything edited since the passes above.
    let pushed = if google && calendar.read_only {
        if db.with(|conn| store::unsent(conn, &calendar.account, Some(&calendar.id)))? > 0 {
            // Keep unsent edits (and moves waiting for this destination) safe.
            // They can resume if access is restored, but this sync is incomplete.
            report.fail(anyhow!(
                "Google Calendar is read-only; pending edits were kept"
            ));
        }
        Pushed::default()
    } else {
        push(db, client, calendar, Pass::Writes, &mut HashSet::new())?
    };
    report.pushed += pushed.sent;
    report.pulled += pushed.conflicts;
    // An edit the server refuses stays queued; pull unless we're throttled.
    if let Some(err) = pushed.error {
        if err.is::<RateLimited>() {
            return Err(err);
        }
        report.fail(err);
    }
    let remote_ctag = remote.map(|r| r.ctag.as_str()).unwrap_or_default();
    // Nothing changed on the server since the last sync, and nothing was sent
    // or refused just now that would have changed it.
    let quiet = pushed.sent == 0 && pushed.conflicts == 0 && !needs_pull;
    // Some servers answer a sync token they no longer know with everything
    // they hold, which looks like a delta and so hides deletions. A daily
    // full listing catches those.
    let relist = !google && crate::store::now_unix() - calendar.listed_at > RELIST_AFTER_SECS;
    if quiet && !relist && !remote_ctag.is_empty() && remote_ctag == calendar.ctag {
        return Ok(());
    }

    let known = db.with(|conn| store::objects(conn, &calendar.id))?;
    let supports_sync = remote.is_some_and(|r| !r.sync_token.is_empty());
    let delta = if google {
        let token = &calendar.sync_token;
        let (mut changes, full) = match client.changes(&calendar.url, token) {
            Ok(changes) => (changes, token.is_empty()),
            Err(err) if err.is::<SyncTokenInvalid>() && !token.is_empty() => {
                (client.changes(&calendar.url, "")?, true)
            }
            Err(err) => return Err(err),
        };
        // Location, REPORT, and the saved href may encode the same path
        // differently (for example @ versus %40 in the account segment).
        let href_key = |url: &str| {
            percent_encoding::percent_decode_str(url)
                .decode_utf8_lossy()
                .into_owned()
        };
        let urls: HashMap<_, _> = known
            .iter()
            .map(|object| (href_key(&object.url), &object.url))
            .collect();
        for url in changes
            .changed
            .iter_mut()
            .map(|entry| &mut entry.url)
            .chain(&mut changes.removed)
        {
            if let Some(known) = urls.get(&href_key(url)) {
                url.clone_from(known);
            }
        }
        if full {
            changes = full_sync_changes(changes, &known);
        }
        if changes.sync_token.is_empty() {
            return Err(anyhow!("Google Calendar did not return a sync token"));
        }
        Some(changes)
    } else if supports_sync && !relist {
        match client.changes(&calendar.url, &calendar.sync_token) {
            Ok(changes) => Some(changes),
            Err(err) if err.is::<SyncTokenInvalid>() => None,
            Err(err) => return Err(err),
        }
    } else {
        None
    };
    let listed = delta.is_none();
    let (changed, mut removed, token) = match delta {
        Some(delta) => (delta.changed, delta.removed, delta.sync_token),
        None => {
            let listed = client.list(&calendar.url)?;
            let removed = known
                .iter()
                .filter(|k| k.state != CREATED && !listed.iter().any(|e| e.url == k.url))
                .map(|k| k.url.clone())
                .collect();
            let token = remote.map(|r| r.sync_token.clone()).unwrap_or_default();
            (listed, removed, token)
        }
    };
    // Read Google's copy after writes too. Google can rewrite the event and
    // return the rewritten version's etag in response to the PUT.
    let to_fetch: Vec<String> = changed
        .iter()
        .filter(|entry| {
            (google && (!quiet || calendar.ctag.is_empty())) || !is_current(&known, entry)
        })
        .map(|entry| entry.url.clone())
        .collect();
    let fetched = if to_fetch.is_empty() {
        super::Fetched::default()
    } else {
        client.fetch(&calendar.url, &to_fetch)?
    };
    removed.extend(fetched.gone);

    report.pulled += db.with(|conn| {
        // A visibility change invalidates the listing chosen at the start of
        // the pull. The next sync must read using the new selection.
        if !store::calendar(conn, &calendar.id)?.is_some_and(|current| {
            current.syncs_events() == calendar.syncs_events()
                && current.syncs_tasks() == calendar.syncs_tasks()
        }) {
            return Ok(0);
        }
        let mut pulled = 0;
        for object in &fetched.objects {
            pulled += apply_remote(conn, calendar, object)? as usize;
        }
        for url in &removed {
            pulled += apply_removal(conn, calendar, url)? as usize;
        }
        // Calendar List has no ctag. Keep the empty value reserved for a
        // pending refetch after a push, including pushes made before upgrade.
        let saved_ctag = if google && remote_ctag.is_empty() {
            "meron:google-list"
        } else {
            remote_ctag
        };
        if listed && calendar.syncs_tasks() {
            todo::clear_local_metadata(conn, &calendar.id)?;
        }
        store::set_synced(conn, &calendar.id, saved_ctag, &token, listed)?;
        Ok(pulled)
    })?;
    Ok(())
}

fn is_current(known: &[DavObject], entry: &Entry) -> bool {
    known
        .iter()
        .any(|k| k.url == entry.url && !k.etag.is_empty() && k.etag == entry.etag)
}

/// Send one kind of this calendar's local edits. Creates the server refused
/// for their UID are added to `uid_conflicts` and kept pending.
fn push(
    db: &impl Db,
    client: &Client,
    calendar: &DavCalendar,
    pass: Pass,
    uid_conflicts: &mut HashSet<String>,
) -> Result<Pushed> {
    let pending = db.with(|conn| store::pending(conn, &calendar.id))?;
    let mut pushed = Pushed::default();
    for object in pending {
        if todo::is_task(&object.local_id) && calendar.read_only {
            pushed.error.get_or_insert_with(|| {
                anyhow!("This calendar is read-only; pending task edits were kept")
            });
            continue;
        }
        let result = match (pass, object.state == DELETED) {
            (Pass::Deletions, true) => push_deletion(db, client, calendar, &object, uid_conflicts),
            (Pass::Writes, false) => push_write(db, client, calendar, &object, uid_conflicts),
            _ => continue,
        };
        match result {
            Ok(Sent::Done) => pushed.sent += 1,
            Ok(Sent::Conflict) => pushed.conflicts += 1,
            Ok(Sent::Waiting) => {}
            Err(err) if err.is::<AuthFailed>() => return Err(err),
            Err(err) if err.is::<RateLimited>() => {
                pushed.error = Some(err);
                break;
            }
            // One object the server refuses does not hold up the others.
            Err(err) => {
                pushed.error.get_or_insert(err);
            }
        }
    }
    Ok(pushed)
}

enum Sent {
    Done,
    /// The server's copy changed since: dropped here, to be fetched.
    Conflict,
    /// Not sent yet, on purpose.
    Waiting,
}

fn push_deletion(
    db: &impl Db,
    client: &Client,
    calendar: &DavCalendar,
    object: &DavObject,
    uid_conflicts: &HashSet<String>,
) -> Result<Sent> {
    // Still to be deleted? An undo since puts the event back instead.
    let Some(object) = db
        .with(|conn| store::object(conn, &object.calendar, &object.url))?
        .filter(|row| row.state == DELETED)
    else {
        return Ok(Sent::Waiting);
    };
    if !object.moved_to.is_empty() {
        // The event left this calendar for another: delete it here only once
        // it is there, or when the server will not take it there until it
        // is gone from here.
        let destination = db.with(|conn| store::object_at(conn, &object.moved_to))?;
        let landed = destination.as_ref().is_none_or(|d| d.state != CREATED);
        if !landed && !uid_conflicts.contains(&object.moved_to) {
            return Ok(Sent::Waiting);
        }
    }
    // Never delete without knowing which version: another client's edit
    // since must not go with it. Only a server that hands out no versions at
    // all is sent an unconditional DELETE.
    let etag = match object.etag.as_str() {
        "" => client.get(&object.url)?.map(|current| current.etag),
        etag => Some(etag.to_string()),
    };
    let outcome = match etag {
        // Gone already.
        None => Sent::Done,
        Some(etag) => {
            match client.delete(&object.url, Some(etag.as_str()).filter(|e| !e.is_empty())) {
                Ok(()) => Sent::Done,
                Err(err) if err.is::<PreconditionFailed>() => Sent::Conflict,
                Err(err) => return Err(err),
            }
        }
    };
    // Changed on the server since: its version comes back here.
    let server = match outcome {
        Sent::Conflict => client.get(&object.url)?,
        _ => None,
    };
    db.with(|conn| {
        match store::object(conn, &object.calendar, &object.url)? {
            // Undone while the DELETE was out: back here, and gone there
            // unless the server kept it, so it goes up again as new.
            Some(current) if current.state != DELETED && !current.local_id.is_empty() => {
                store::save_object(
                    conn,
                    &DavObject {
                        etag: String::new(),
                        state: if server.is_some() { CHANGED } else { CREATED }.into(),
                        moved_to: String::new(),
                        ..current
                    },
                )
            }
            _ => {
                store::delete_object(conn, &object.calendar, &object.url)?;
                match &server {
                    Some(copy) => apply_remote(conn, calendar, copy).map(drop),
                    None => Ok(()),
                }
            }
        }
    })?;
    Ok(outcome)
}

fn push_write(
    db: &impl Db,
    client: &Client,
    calendar: &DavCalendar,
    object: &DavObject,
    uid_conflicts: &mut HashSet<String>,
) -> Result<Sent> {
    // The queue row and its event as they are now, not as `pending` saw
    // them: the user may have deleted or moved the event since.
    let (row, content) = db.with(|conn| {
        let row = store::object(conn, &object.calendar, &object.url)?
            .filter(|r| r.state == CREATED || r.state == CHANGED);
        let content = match &row {
            Some(row) => outgoing(conn, &row.local_id)?,
            None => None,
        };
        Ok((row, content))
    })?;
    let Some(row) = row else {
        return Ok(Sent::Waiting);
    };
    let Some(content) = content.filter(|ics| !ics.is_empty()) else {
        // The event is gone without a deletion recorded; nothing to send.
        db.with(|conn| store::delete_object(conn, &row.calendar, &row.url))?;
        return Ok(Sent::Waiting);
    };
    let mut create = row.state == CREATED;
    let mut etag = row.etag.clone();
    // An update whose version is unknown (its last PUT returned none) asks
    // for it, rather than going up as a create the server must refuse.
    if !create && etag.is_empty() {
        match client.get(&row.url)? {
            Some(current) => etag = current.etag,
            None if client.google => {
                take_server_copy(db, client, calendar, &row, &content)?;
                return Ok(Sent::Conflict);
            }
            None => create = true,
        }
    }
    let etag = Some(etag.as_str()).filter(|e| !e.is_empty());
    if client.google && !create && etag.is_none() {
        return Err(anyhow!(
            "Google Calendar did not return an event version for editing"
        ));
    }
    match client.put(&row.url, &content, if create { None } else { etag }) {
        Ok(written) => {
            // The server had the event already, so nothing went up: for an
            // accepted invitation, the copy Google's own scheduling put in the
            // calendar. That copy is fetched before the create is settled (a
            // failure leaves the create to try again), comes in, and the
            // answer given here goes onto it at the next sync.
            let invite = if written.found {
                db.with(|conn| invite_for(conn, &row))?
            } else {
                None
            };
            let server_copy = match &invite {
                Some(_) => match client.get(&written.url)? {
                    Some(copy) => Some(copy),
                    // Listed, then not there: the create tries again.
                    None => return Ok(Sent::Waiting),
                },
                None => None,
            };
            let url = written.url.clone();
            db.with(|conn| {
                if client.google {
                    // If we get throttled before the pull, still fetch Google's
                    // rewritten copy on the next sync, even at the PUT's etag.
                    store::invalidate_ctag(conn, &calendar.id)?;
                }
                complete_write(conn, &row, &content, written)?;
                if let (Some(id), Some(server)) = (&invite, &server_copy) {
                    // Not edited, moved or deleted since.
                    let settled = store::object(conn, &calendar.id, &url)?
                        .is_some_and(|o| o.state.is_empty() && &o.local_id == id);
                    if settled {
                        take_in(conn, calendar, server, true)?;
                        store::mark_changed(conn, id)?;
                    }
                }
                Ok(())
            })?;
            Ok(Sent::Done)
        }
        // Server wins: its copy replaces the edit here, now.
        Err(err) if err.is::<PreconditionFailed>() => {
            take_server_copy(db, client, calendar, &row, &content)?;
            Ok(Sent::Conflict)
        }
        Err(err) if create && err.is::<UidConflict>() => {
            uid_conflicts.insert(row.url.clone());
            Ok(Sent::Waiting)
        }
        Err(err) => Err(err),
    }
}

/// The invitation event whose create the queue row `row` is, if it is one.
fn invite_for(conn: &Connection, row: &DavObject) -> Result<Option<String>> {
    if row.local_id.is_empty() || todo::is_task(&row.local_id) {
        return Ok(None);
    }
    Ok(db::event(conn, &row.local_id)?
        .filter(|event| !event.invite_uid.is_empty())
        .map(|event| event.id))
}

/// Record a PUT that went through, against the queue row as it is now.
fn complete_write(conn: &Connection, sent: &DavObject, ics: &str, written: Written) -> Result<()> {
    let saved = match store::object(conn, &sent.calendar, &sent.url)? {
        // Deleted, or moved to another calendar, while the create was out:
        // the server has it now, so it has to go from there too, after the
        // copy it moved to has landed.
        None => DavObject {
            calendar: sent.calendar.clone(),
            url: sent.url.clone(),
            state: DELETED.into(),
            moved_to: store::object_for_event(conn, &sent.local_id)?
                .filter(|moved| moved.calendar != sent.calendar)
                .map(|moved| moved.url)
                .unwrap_or_default(),
            ..Default::default()
        },
        // Deleted, moved or edited again while the PUT was out: still to do,
        // now against the version just written.
        Some(current) if current.state != sent.state || current.local_id != sent.local_id => {
            current
        }
        Some(current)
            if outgoing(conn, &current.local_id)?.is_some_and(|content| content != ics) =>
        {
            DavObject {
                state: CHANGED.into(),
                ..current
            }
        }
        Some(current) => DavObject {
            state: String::new(),
            ..current
        },
    };
    let saved = DavObject {
        etag: written.etag,
        ..saved
    };
    if written.url == saved.url {
        return store::save_object(conn, &saved);
    }

    // Updating the queue key and the moves waiting for this object must
    // land together. The event itself retains its local ID.
    let tx = conn.unchecked_transaction()?;
    if let Some(previous) = store::object(&tx, &saved.calendar, &written.url)? {
        if !previous.state.is_empty() {
            return Err(anyhow!(
                "calendar event URL changed to an object with pending edits"
            ));
        }
        if !previous.local_id.is_empty() && previous.local_id != saved.local_id {
            if let Some(content) = outgoing(&tx, &previous.local_id)?
                && ics::uid_of(&content) != ics::uid_of(ics)
            {
                return Err(anyhow!("calendar event URL changed to a different event"));
            }
            remove_local(&tx, &previous.local_id)?;
        }
    }
    store::delete_object(&tx, &saved.calendar, &saved.url)?;
    store::retarget_moves(&tx, &saved.url, &written.url)?;
    store::save_object(
        &tx,
        &DavObject {
            url: written.url,
            ..saved
        },
    )?;
    tx.commit()?;
    Ok(())
}

/// The server refused a write because its copy changed: fetch that copy and
/// let it replace the one here, unless the user has changed it again since.
fn take_server_copy(
    db: &impl Db,
    client: &Client,
    calendar: &DavCalendar,
    sent: &DavObject,
    sent_ics: &str,
) -> Result<()> {
    let server = client.get(&sent.url)?;
    db.with(|conn| {
        let Some(current) = store::object(conn, &sent.calendar, &sent.url)? else {
            return Ok(());
        };
        if current.state != sent.state
            || current.local_id != sent.local_id
            || outgoing(conn, &current.local_id)?.is_some_and(|content| content != sent_ics)
        {
            return Ok(());
        }
        // A create refused because the server put its own copy of an
        // invitation at the same name: that copy becomes the filed one, and
        // the answer given here still goes onto it.
        // Only a copy of that invitation: an unrelated event at the name is
        // the server's own, not one to write over.
        let adopting = current.state == CREATED
            && invite_for(conn, &current)?.is_some()
            && server
                .as_ref()
                .is_some_and(|object| ics::uid_of(&object.ics) == ics::uid_of(sent_ics));
        let local_id = current.local_id.clone();
        if current.state == CREATED && !adopting && invite_for(conn, &current)?.is_some() {
            // An unrelated event has the invitation's name there: the
            // invitation stays on this device, that event the server's.
            store::delete_object(conn, &current.calendar, &current.url)?;
            if let Some(mut event) = db::event(conn, &local_id)? {
                event.calendar.clear();
                db::save_event(conn, &event)?;
            }
            return match &server {
                Some(object) => take_in(conn, calendar, object, false).map(drop),
                None => Ok(()),
            };
        }
        store::save_object(
            conn,
            &DavObject {
                etag: String::new(),
                state: String::new(),
                moved_to: String::new(),
                ..current
            },
        )?;
        match &server {
            Some(object) => {
                take_in(conn, calendar, object, adopting)?;
                if adopting {
                    store::mark_changed(conn, &local_id)?;
                }
                Ok(())
            }
            None => apply_removal(conn, calendar, &sent.url).map(drop),
        }
    })
}

/// Take in one object from the server. Returns whether the calendar changed.
fn apply_remote(conn: &Connection, calendar: &DavCalendar, object: &super::Object) -> Result<bool> {
    take_in(conn, calendar, object, false)
}

/// [`apply_remote`]. `adopting`: the object is the server's own copy of an
/// invitation filed here and not yet sent, which it becomes; the answer and
/// notes given here are still to go onto it, so they are kept.
fn take_in(
    conn: &Connection,
    calendar: &DavCalendar,
    object: &super::Object,
    adopting: bool,
) -> Result<bool> {
    let known = store::object(conn, &calendar.id, &object.url)?;
    // Edited here and not yet sent (its PUT failed): keep the edit.
    if known.as_ref().is_some_and(|k| !k.state.is_empty()) {
        return Ok(false);
    }
    let local_id = known
        .as_ref()
        .map(|k| k.local_id.clone())
        .unwrap_or_default();
    if calendar.syncs_tasks()
        && let Some(task) = ics::task_from_ics(&object.ics)
    {
        let changed = todo::apply(conn, calendar, object, task, &local_id)?;
        if !local_id.is_empty() && !todo::is_task(&local_id) {
            db::delete_event(conn, &local_id)?;
        }
        return Ok(changed);
    }
    let Some(mut event) = calendar
        .syncs_events()
        .then(|| ics::event_from_ics(&object.ics))
        .flatten()
    else {
        // Remember unused objects so they are not fetched again.
        let removed = remove_local(conn, &local_id)?;
        store::save_object(
            conn,
            &DavObject {
                calendar: calendar.id.clone(),
                url: object.url.clone(),
                etag: object.etag.clone(),
                ..Default::default()
            },
        )?;
        return Ok(removed);
    };
    let adopted = if local_id.is_empty() {
        unsent_invite(conn, calendar, &event)?
    } else {
        None
    };
    // The answer given here still goes up, onto the server's copy.
    let state = if adopted.is_some() { CHANGED } else { "" };
    let adopting = adopting || adopted.is_some();
    let existing = if adopted.is_some() {
        adopted
    } else if local_id.is_empty() || todo::is_task(&local_id) {
        None
    } else {
        db::event(conn, &local_id)?
    };
    event.id = existing
        .as_ref()
        .map(|e| e.id.clone())
        .unwrap_or_else(|| crate::tasks::new_id("event"));
    event.calendar = calendar.id.clone();
    // Alerts are this device's; the server's copy does not carry them.
    event.alerts = existing.as_ref().and_then(|e| e.alerts.clone());
    // So is which invitation it is, and the answer given to it.
    if let Some(filed) = existing.as_ref().filter(|e| !e.invite_uid.is_empty()) {
        let revision = |ics: &str| crate::calendar::parse_invite(ics).map_or(0, |i| i.sequence);
        if adopting && revision(&event.ics) <= revision(&filed.ics) {
            // Not sent yet: what was filed here goes onto the server's copy
            // whole (the answer, the notes, the dates answered one by one),
            // at that copy's name and version.
            event = crate::store::CalendarEvent {
                calendar: calendar.id.clone(),
                ..filed.clone()
            };
            crate::calendar::events::keep_own_notes(&mut event);
        } else if adopting {
            // The server has the organizer's newer revision already: that,
            // with the answer and notes given here.
            event.account = filed.account.clone();
            event.thread_id = filed.thread_id.clone();
            event.message_id = filed.message_id.clone();
            event.invite_uid = filed.invite_uid.clone();
            event.recurrence_id = filed.recurrence_id;
            event.response = filed.response.clone();
            event.notes = filed.notes.clone();
            crate::calendar::events::keep_own_notes(&mut event);
        } else {
            event.account = filed.account.clone();
            event.thread_id = filed.thread_id.clone();
            event.message_id = filed.message_id.clone();
            event.invite_uid = filed.invite_uid.clone();
            event.recurrence_id = filed.recurrence_id;
            event.response = filed.response.clone();
            take_server_answer(conn, &mut event)?;
        }
    }
    if todo::is_task(&local_id) {
        todo::remove(conn, &local_id)?;
    }
    let unchanged = existing
        .as_ref()
        .is_some_and(|e| e.ics == event.ics && e.calendar == event.calendar);
    if !unchanged {
        db::save_event(conn, &event)?;
    }
    store::save_object(
        conn,
        &DavObject {
            calendar: calendar.id.clone(),
            url: object.url.clone(),
            etag: object.etag.clone(),
            local_id: event.id.clone(),
            state: state.into(),
            ..Default::default()
        },
    )?;
    // An invitation answered on another device: linked to its mail here,
    // once its object is known, so a newer revision linking applies goes up.
    if !unchanged
        && event.invite_uid.is_empty()
        && let Some(uid) = ics::uid_of(&event.ics)
    {
        let _ = crate::calendar::events::link_synced_invite(conn, &uid);
    }
    Ok(!unchanged)
}

/// Answered again on another device: the answer a filed invitation's server
/// copy gives now, to the revision it holds. One still awaited there keeps
/// the answer given here, as does one given here to a newer revision.
fn take_server_answer(conn: &Connection, event: &mut crate::store::CalendarEvent) -> Result<()> {
    let Some(answer) = crate::calendar::events::server_answer(conn, &event.account, &event.ics)
    else {
        return Ok(());
    };
    let sequence = crate::calendar::parse_invite(&event.ics).map_or(0, |i| i.sequence);
    let recorded =
        db::invite_response(conn, &event.account, &event.invite_uid, event.recurrence_id)?;
    if recorded.as_ref().is_some_and(|r| r.sequence > sequence) {
        return Ok(());
    }
    let same = answer.as_str() == event.response
        && recorded
            .as_ref()
            .is_some_and(|r| r.response == answer.as_str() && r.sequence == sequence);
    if !same {
        event.response = answer.as_str().to_string();
        db::record_invite_response(
            conn,
            &event.account,
            &event.invite_uid,
            event.recurrence_id,
            answer.as_str(),
            sequence,
        )?;
    }
    Ok(())
}

/// An invitation filed in `calendar` whose create is not sent yet, when the
/// server already has the event `server` (the same UID) under another name:
/// its own scheduling put it there. That copy becomes the filed one, and the
/// create that the server would refuse for its UID goes.
fn unsent_invite(
    conn: &Connection,
    calendar: &DavCalendar,
    server: &crate::store::CalendarEvent,
) -> Result<Option<crate::store::CalendarEvent>> {
    let Some(uid) = ics::uid_of(&server.ics) else {
        return Ok(None);
    };
    for object in store::pending(conn, &calendar.id)? {
        if object.state != CREATED || object.local_id.is_empty() || todo::is_task(&object.local_id)
        {
            continue;
        }
        let Some(filed) = db::event(conn, &object.local_id)? else {
            continue;
        };
        if filed.invite_uid.is_empty() || ics::uid_of(&filed.ics).as_deref() != Some(&uid) {
            continue;
        }
        store::delete_object(conn, &calendar.id, &object.url)?;
        store::retarget_moves(conn, &object.url, "")?;
        return Ok(Some(filed));
    }
    Ok(None)
}

/// The server no longer has `url`. Returns whether an event went.
fn apply_removal(conn: &Connection, calendar: &DavCalendar, url: &str) -> Result<bool> {
    let Some(known) = store::object(conn, &calendar.id, url)? else {
        return Ok(false);
    };
    // Created here and not yet sent: the server never had it.
    if known.state == CREATED {
        return Ok(false);
    }
    store::delete_object(conn, &calendar.id, url)?;
    remove_local(conn, &known.local_id)
}

fn outgoing(conn: &Connection, id: &str) -> Result<Option<String>> {
    if todo::is_task(id) {
        return todo::outgoing(conn, id);
    }
    Ok(db::event(conn, id)?.map(|event| {
        if event.invite_uid.is_empty() {
            return event.ics;
        }
        // An accepted invitation: the organizer's event, answered, unless
        // it is a newer revision than the answer (an update applied unasked),
        // which still asks there as here.
        let response = crate::calendar::Response::parse(&event.response)
            .unwrap_or(crate::calendar::Response::Accepted);
        let sequence = crate::calendar::parse_invite(&event.ics).map_or(0, |i| i.sequence);
        let answered =
            db::invite_response(conn, &event.account, &event.invite_uid, event.recurrence_id)
                .ok()
                .flatten()
                .is_none_or(|recorded| recorded.sequence >= sequence);
        crate::calendar::calendar_object(
            &event.ics,
            &crate::store::self_addrs(conn, &event.account),
            answered.then_some(response),
        )
    }))
}

fn remove_local(conn: &Connection, id: &str) -> Result<bool> {
    if id.is_empty() {
        Ok(false)
    } else if todo::is_task(id) {
        todo::remove(conn, id)
    } else {
        db::delete_event(conn, id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::store::run_migrations(&conn).unwrap();
        conn
    }

    fn calendar(conn: &Connection) -> DavCalendar {
        store::reconcile_calendars(
            conn,
            "dav-1",
            &[Calendar {
                url: "https://dav.example.com/cal/".into(),
                name: "Work".into(),
                ..Default::default()
            }],
        )
        .unwrap()
        .remove(0)
    }

    const SERVER: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:inv-cal\r\n\
DTSTART:20261008T180000Z\r\nDTEND:20261008T190000Z\r\nSUMMARY:Review (moved)\r\n\
ORGANIZER:mailto:maya@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    fn filed(conn: &Connection, calendar: &DavCalendar) -> crate::store::CalendarEvent {
        let mut event = crate::store::CalendarEvent {
            id: "event-inv".into(),
            title: "Review".into(),
            account: "acct".into(),
            thread_id: "acct#INBOX#t.1".into(),
            message_id: "inv@x".into(),
            invite_uid: "inv-cal".into(),
            response: "tentative".into(),
            ics: SERVER.replace("Review (moved)", "Review"),
            ..Default::default()
        };
        event.calendar = calendar.id.clone();
        db::save_event(conn, &event).unwrap()
    }

    #[test]
    fn the_servers_copy_of_a_filed_invitation_stays_that_invitation() {
        let conn = memory();
        let calendar = calendar(&conn);
        let event = filed(&conn, &calendar);
        let url = "https://dav.example.com/cal/inv-cal.ics";
        store::save_object(
            &conn,
            &DavObject {
                calendar: calendar.id.clone(),
                url: url.into(),
                etag: "\"1\"".into(),
                local_id: event.id.clone(),
                ..Default::default()
            },
        )
        .unwrap();
        let object = super::super::Object {
            url: url.into(),
            etag: "\"2\"".into(),
            ics: SERVER.into(),
        };
        assert!(apply_remote(&conn, &calendar, &object).unwrap());
        let pulled = db::event(&conn, &event.id).unwrap().unwrap();
        assert_eq!(pulled.title, "Review (moved)");
        assert_eq!(pulled.invite_uid, "inv-cal");
        assert_eq!(pulled.response, "tentative");
        assert_eq!(pulled.thread_id, "acct#INBOX#t.1");
        assert_eq!(pulled.account, "acct");
    }

    #[test]
    fn a_tentative_split_series_shows_before_and_after_caldav_sync() {
        use crate::calendar::{Response, events, filed_event_id, parse_invite};

        let conn = memory();
        let calendar = calendar(&conn);
        conn.execute(
            "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
            [],
        )
        .unwrap();
        db::setting_set(
            &conn,
            events::INVITE_CALENDAR_SETTING_KEY,
            &serde_json::json!(calendar.id),
        )
        .unwrap();
        let request = SERVER
            .replace("VERSION:2.0", "VERSION:2.0\r\nMETHOD:REQUEST")
            .replace("inv-cal", "review_R20261008T180000@google.com")
            .replace(
                "END:VEVENT",
                "RRULE:FREQ=WEEKLY;WKST=SU;COUNT=3;BYDAY=TH\r\n\
                 ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:sam@example.org\r\nEND:VEVENT",
            );
        let invite = parse_invite(&request).unwrap();
        db::record_invite_response(&conn, "acct", &invite.uid, 0, "tentative", invite.sequence)
            .unwrap();
        events::record_invite_event(
            &conn,
            "acct",
            "acct#INBOX#t.1",
            "inv@x",
            &invite,
            Response::Tentative,
        )
        .unwrap();
        let id = filed_event_id(&conn, "acct", &invite);
        let assert_visible = || {
            let week = 7 * 86_400;
            let payload =
                events::events_payload(&conn, invite.start, invite.start + 3 * week, false)
                    .unwrap();
            let dates = payload["events"].as_array().unwrap();
            assert_eq!(dates.len(), 3, "{payload}");
            for (index, date) in dates.iter().enumerate() {
                assert_eq!(date["id"], id);
                assert_eq!(date["start"], invite.start + index as i64 * week);
                assert_eq!(date["response"], "tentative");
            }
        };
        assert_visible();

        let row = store::object_for_event(&conn, &id).unwrap().unwrap();
        assert_eq!(row.state, CREATED);
        let sent = outgoing(&conn, &id).unwrap().unwrap();
        assert!(sent.contains("PARTSTAT=TENTATIVE"));
        let written = Written {
            url: "https://dav.example.com/cal/google-split.ics".into(),
            etag: "\"1\"".into(),
            found: false,
        };
        let url = written.url.clone();
        complete_write(&conn, &row, &sent, written).unwrap();
        apply_remote(
            &conn,
            &calendar,
            &super::super::Object {
                url,
                etag: "\"2\"".into(),
                ics: sent,
            },
        )
        .unwrap();
        assert_visible();
    }

    #[test]
    fn a_server_copy_under_another_name_takes_the_unsent_invitation_in() {
        let conn = memory();
        let calendar = calendar(&conn);
        let event = filed(&conn, &calendar);
        let ours = "https://dav.example.com/cal/inv-cal.ics";
        store::save_object(
            &conn,
            &DavObject {
                calendar: calendar.id.clone(),
                url: ours.into(),
                local_id: event.id.clone(),
                state: CREATED.into(),
                ..Default::default()
            },
        )
        .unwrap();
        let theirs = "https://dav.example.com/cal/0f3c.ics";
        let object = super::super::Object {
            url: theirs.into(),
            etag: "\"1\"".into(),
            ics: SERVER.into(),
        };
        apply_remote(&conn, &calendar, &object).unwrap();
        assert_eq!(db::all_events(&conn).unwrap().len(), 1);
        assert_eq!(store::object(&conn, &calendar.id, ours).unwrap(), None);
        let linked = store::object(&conn, &calendar.id, theirs).unwrap().unwrap();
        assert_eq!(linked.local_id, event.id);
        // The answer still goes up, onto their copy.
        assert_eq!(linked.state, CHANGED);
        assert_eq!(
            db::event(&conn, &event.id).unwrap().unwrap().invite_uid,
            "inv-cal"
        );
    }

    #[test]
    fn an_invitation_goes_up_answered() {
        let conn = memory();
        let calendar = calendar(&conn);
        let mut event = filed(&conn, &calendar);
        event.ics = SERVER.replace("VERSION:2.0\r\n", "VERSION:2.0\r\nMETHOD:REQUEST\r\n");
        db::save_event(&conn, &event).unwrap();
        let sent = outgoing(&conn, &event.id).unwrap().unwrap();
        assert!(!sent.contains("METHOD"), "{sent}");
        assert!(sent.contains("UID:inv-cal"), "{sent}");
    }

    #[test]
    fn a_pulled_event_already_answered_elsewhere_links_to_its_mail() {
        let conn = memory();
        let calendar = calendar(&conn);
        conn.execute(
            "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
            [],
        )
        .unwrap();
        let answered = SERVER.replace(
            "END:VEVENT",
            "ATTENDEE;PARTSTAT=ACCEPTED:mailto:sam@example.org\r\nEND:VEVENT",
        );
        let invite = crate::calendar::parse_invite(
            &answered.replace("VERSION:2.0\r\n", "VERSION:2.0\r\nMETHOD:REQUEST\r\n"),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages (account, folder, msg_id, uid, thread_key, json)
             VALUES ('acct', 'INBOX', '7', 7, 'msg:inv@x', ?1)",
            [serde_json::json!({ "message_id": "inv@x", "invite": invite }).to_string()],
        )
        .unwrap();
        let object = super::super::Object {
            url: "https://dav.example.com/cal/inv-cal.ics".into(),
            etag: "\"1\"".into(),
            ics: answered,
        };
        apply_remote(&conn, &calendar, &object).unwrap();
        let events = db::all_events(&conn).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].invite_uid, "inv-cal");
        assert_eq!(events[0].response, "accepted");
        assert_eq!(events[0].message_id, "inv@x");
    }

    #[test]
    fn an_invitation_google_already_has_gets_the_answer_on_googles_copy() {
        use super::super::tests::{GOOGLE_COLLECTION, google_fixture, google_store, serve_google};
        let (client, listener) = google_fixture();
        let (conn, calendar) = google_store(&client, false);
        let event = filed(&conn, &calendar);
        let queued = format!("{}/inv-cal.ics", client.server);
        store::save_object(
            &conn,
            &DavObject {
                calendar: calendar.id.clone(),
                url: queued.clone(),
                local_id: event.id.clone(),
                state: CREATED.into(),
                ..Default::default()
            },
        )
        .unwrap();
        let theirs = SERVER.replace(
            "END:VEVENT",
            "X-GOOGLE-CONFERENCE:https://meet.example.test/x\r\nEND:VEVENT",
        );
        let canonical = format!("{GOOGLE_COLLECTION}/google-own-id.ics");
        let received = serve_google(
            listener,
            vec![
                // Not at the queued name...
                ("404 Not Found", "".into(), "".into()),
                // ...but Google has the UID, under its own name...
                (
                    "207 Multi-Status",
                    "".into(),
                    format!(
                        r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:response><d:href>{canonical}</d:href>
                <d:propstat><d:prop><c:calendar-data><![CDATA[{theirs}]]></c:calendar-data></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
                </d:response></d:multistatus>"#
                    ),
                ),
                // ...and hands over its copy.
                ("200 OK", "ETag: \"g1\"\r\n".into(), theirs.clone()),
            ],
        );
        let pending = store::pending(&conn, &calendar.id).unwrap().remove(0);
        let sent = push_write(&conn, &client, &calendar, &pending, &mut HashSet::new()).unwrap();
        assert!(matches!(sent, Sent::Done));
        assert_eq!(received.into_iter().count(), 3);

        let objects = store::pending(&conn, &calendar.id).unwrap();
        assert_eq!(objects.len(), 1);
        assert!(objects[0].url.ends_with(&canonical));
        assert_eq!(objects[0].state, CHANGED);
        assert_eq!(objects[0].etag, "\"g1\"");
        let answered = db::event(&conn, &event.id).unwrap().unwrap();
        assert_eq!(answered.invite_uid, "inv-cal");
        // What was filed here goes onto Google's copy, at its version.
        assert_eq!(answered.ics, event.ics);
        assert_eq!(db::all_events(&conn).unwrap().len(), 1);
    }

    #[test]
    fn a_failed_fetch_of_googles_copy_leaves_the_create_to_try_again() {
        use super::super::tests::{GOOGLE_COLLECTION, google_fixture, google_store, serve_google};
        let (client, listener) = google_fixture();
        let (conn, calendar) = google_store(&client, false);
        let event = filed(&conn, &calendar);
        let queued = format!("{}/inv-cal.ics", client.server);
        store::save_object(
            &conn,
            &DavObject {
                calendar: calendar.id.clone(),
                url: queued.clone(),
                local_id: event.id.clone(),
                state: CREATED.into(),
                ..Default::default()
            },
        )
        .unwrap();
        let canonical = format!("{GOOGLE_COLLECTION}/google-own-id.ics");
        let _received = serve_google(
            listener,
            vec![
                ("404 Not Found", "".into(), "".into()),
                (
                    "207 Multi-Status",
                    "".into(),
                    format!(
                        r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:response><d:href>{canonical}</d:href>
                <d:propstat><d:prop><c:calendar-data><![CDATA[{SERVER}]]></c:calendar-data></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
                </d:response></d:multistatus>"#
                    ),
                ),
                ("500 Internal Server Error", "".into(), "".into()),
            ],
        );
        let pending = store::pending(&conn, &calendar.id).unwrap().remove(0);
        assert!(push_write(&conn, &client, &calendar, &pending, &mut HashSet::new()).is_err());
        let still = store::object(&conn, &calendar.id, &queued)
            .unwrap()
            .unwrap();
        assert_eq!(still.state, CREATED);
        assert_eq!(still.local_id, event.id);
    }

    #[test]
    fn an_answer_changed_on_another_device_comes_in() {
        let conn = memory();
        let calendar = calendar(&conn);
        conn.execute(
            "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
            [],
        )
        .unwrap();
        let event = filed(&conn, &calendar);
        let url = "https://dav.example.com/cal/inv-cal.ics";
        store::save_object(
            &conn,
            &DavObject {
                calendar: calendar.id.clone(),
                url: url.into(),
                etag: "\"1\"".into(),
                local_id: event.id.clone(),
                ..Default::default()
            },
        )
        .unwrap();
        let answered = |partstat: &str| super::super::Object {
            url: url.into(),
            etag: format!("\"{partstat}\""),
            ics: SERVER.replace(
                "END:VEVENT",
                &format!("ATTENDEE;PARTSTAT={partstat}:mailto:sam@example.org\r\nEND:VEVENT"),
            ),
        };
        // Still awaited there: the answer given here stays.
        apply_remote(&conn, &calendar, &answered("NEEDS-ACTION")).unwrap();
        assert_eq!(
            db::event(&conn, &event.id).unwrap().unwrap().response,
            "tentative"
        );

        apply_remote(&conn, &calendar, &answered("ACCEPTED")).unwrap();
        assert_eq!(
            db::event(&conn, &event.id).unwrap().unwrap().response,
            "accepted"
        );
        assert_eq!(
            db::invite_response(&conn, "acct", "inv-cal", 0)
                .unwrap()
                .unwrap()
                .response,
            "accepted"
        );
    }

    #[test]
    fn taking_in_the_servers_copy_keeps_the_answer_and_notes_given_here() {
        let conn = memory();
        let calendar = calendar(&conn);
        conn.execute(
            "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
            [],
        )
        .unwrap();
        let mut event = filed(&conn, &calendar);
        event.notes = "Bring slides".into();
        db::save_event(&conn, &event).unwrap();
        store::save_object(
            &conn,
            &DavObject {
                calendar: calendar.id.clone(),
                url: "https://dav.example.com/cal/inv-cal.ics".into(),
                local_id: event.id.clone(),
                state: CREATED.into(),
                ..Default::default()
            },
        )
        .unwrap();
        // The server's copy, answered long ago and described by the organizer.
        let object = super::super::Object {
            url: "https://dav.example.com/cal/0f3c.ics".into(),
            etag: "\"1\"".into(),
            ics: SERVER.replace(
                "END:VEVENT",
                "DESCRIPTION:Agenda\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:sam@example.org\r\nEND:VEVENT",
            ),
        };
        apply_remote(&conn, &calendar, &object).unwrap();
        let taken = db::event(&conn, &event.id).unwrap().unwrap();
        assert_eq!(taken.response, "tentative");
        assert_eq!(taken.notes, "Bring slides");
        assert!(
            taken.ics.contains("DESCRIPTION:Bring slides"),
            "{}",
            taken.ics
        );
        assert_eq!(
            store::object(&conn, &calendar.id, &object.url)
                .unwrap()
                .unwrap()
                .state,
            CHANGED
        );
        assert_eq!(
            db::invite_response(&conn, "acct", "inv-cal", 0).unwrap(),
            None
        );
    }

    #[test]
    fn googles_copy_gone_after_listing_leaves_the_create_queued() {
        use super::super::tests::{GOOGLE_COLLECTION, google_fixture, google_store, serve_google};
        let (client, listener) = google_fixture();
        let (conn, calendar) = google_store(&client, false);
        let event = filed(&conn, &calendar);
        let queued = format!("{}/inv-cal.ics", client.server);
        store::save_object(
            &conn,
            &DavObject {
                calendar: calendar.id.clone(),
                url: queued.clone(),
                local_id: event.id.clone(),
                state: CREATED.into(),
                ..Default::default()
            },
        )
        .unwrap();
        let canonical = format!("{GOOGLE_COLLECTION}/google-own-id.ics");
        let _received = serve_google(
            listener,
            vec![
                ("404 Not Found", "".into(), "".into()),
                (
                    "207 Multi-Status",
                    "".into(),
                    format!(
                        r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:response><d:href>{canonical}</d:href>
                <d:propstat><d:prop><c:calendar-data><![CDATA[{SERVER}]]></c:calendar-data></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
                </d:response></d:multistatus>"#
                    ),
                ),
                ("404 Not Found", "".into(), "".into()),
            ],
        );
        let pending = store::pending(&conn, &calendar.id).unwrap().remove(0);
        let sent = push_write(&conn, &client, &calendar, &pending, &mut HashSet::new()).unwrap();
        assert!(matches!(sent, Sent::Waiting));
        assert_eq!(
            store::object(&conn, &calendar.id, &queued)
                .unwrap()
                .unwrap()
                .state,
            CREATED
        );
    }

    #[test]
    fn a_create_refused_for_the_servers_own_copy_takes_it_in_and_still_answers() {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/cal/", listener.local_addr().unwrap());
        let client = Client::new(&base, "sam", "secret", None).unwrap();
        let conn = memory();
        conn.execute(
            "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
            [],
        )
        .unwrap();
        let calendar = store::reconcile_calendars(
            &conn,
            "dav-1",
            &[Calendar {
                url: base.clone(),
                name: "Work".into(),
                ..Default::default()
            }],
        )
        .unwrap()
        .remove(0);
        let event = filed(&conn, &calendar);
        let url = format!("{base}inv-cal.ics");
        store::save_object(
            &conn,
            &DavObject {
                calendar: calendar.id.clone(),
                url: url.clone(),
                local_id: event.id.clone(),
                state: CREATED.into(),
                ..Default::default()
            },
        )
        .unwrap();
        let theirs = SERVER.replace(
            "END:VEVENT",
            "ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:sam@example.org\r\nEND:VEVENT",
        );
        let body = theirs.clone();
        std::thread::spawn(move || {
            for (status, headers, body) in [
                ("412 Precondition Failed", "", String::new()),
                ("200 OK", "ETag: \"s1\"\r\n", body),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                crate::test_support::read_http_request(&mut stream);
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        let pending = store::pending(&conn, &calendar.id).unwrap().remove(0);
        let sent = push_write(&conn, &client, &calendar, &pending, &mut HashSet::new()).unwrap();
        assert!(matches!(sent, Sent::Conflict));
        let row = store::object(&conn, &calendar.id, &url).unwrap().unwrap();
        assert_eq!(row.state, CHANGED);
        assert_eq!(row.etag, "\"s1\"");
        let taken = db::event(&conn, &event.id).unwrap().unwrap();
        assert_eq!(taken.invite_uid, "inv-cal");
        assert_eq!(taken.response, "tentative");
    }

    #[test]
    fn taking_in_the_servers_copy_keeps_dates_declined_here() {
        let conn = memory();
        let calendar = calendar(&conn);
        let mut event = filed(&conn, &calendar);
        event.ics = SERVER.replace(
            "END:VEVENT",
            "RRULE:FREQ=WEEKLY;COUNT=3\r\nEXDATE:20261015T180000Z\r\nEND:VEVENT",
        );
        event.recurring = true;
        db::save_event(&conn, &event).unwrap();
        store::save_object(
            &conn,
            &DavObject {
                calendar: calendar.id.clone(),
                url: "https://dav.example.com/cal/inv-cal.ics".into(),
                local_id: event.id.clone(),
                state: CREATED.into(),
                ..Default::default()
            },
        )
        .unwrap();
        let object = super::super::Object {
            url: "https://dav.example.com/cal/0f3c.ics".into(),
            etag: "\"1\"".into(),
            ics: SERVER.replace("END:VEVENT", "RRULE:FREQ=WEEKLY;COUNT=3\r\nEND:VEVENT"),
        };
        apply_remote(&conn, &calendar, &object).unwrap();
        let taken = db::event(&conn, &event.id).unwrap().unwrap();
        assert!(
            taken.ics.contains("EXDATE:20261015T180000Z"),
            "{}",
            taken.ics
        );
    }

    #[test]
    fn the_same_answer_to_a_newer_revision_is_kept_for_it() {
        let conn = memory();
        let calendar = calendar(&conn);
        conn.execute(
            "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
            [],
        )
        .unwrap();
        let mut event = filed(&conn, &calendar);
        event.response = "accepted".into();
        db::save_event(&conn, &event).unwrap();
        db::record_invite_response(&conn, "acct", "inv-cal", 0, "accepted", 1).unwrap();
        let url = "https://dav.example.com/cal/inv-cal.ics";
        store::save_object(
            &conn,
            &DavObject {
                calendar: calendar.id.clone(),
                url: url.into(),
                etag: "\"1\"".into(),
                local_id: event.id.clone(),
                ..Default::default()
            },
        )
        .unwrap();
        let at = |sequence: i64| {
            super::super::Object {
            url: url.into(),
            etag: format!("\"{sequence}\""),
            ics: SERVER.replace(
                "END:VEVENT",
                &format!(
                    "SEQUENCE:{sequence}\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:sam@example.org\r\nEND:VEVENT"
                ),
            ),
        }
        };
        apply_remote(&conn, &calendar, &at(2)).unwrap();
        let recorded = |conn: &Connection| {
            db::invite_response(conn, "acct", "inv-cal", 0)
                .unwrap()
                .unwrap()
        };
        assert_eq!(recorded(&conn).sequence, 2);
        // An older copy does not take it back.
        db::record_invite_response(&conn, "acct", "inv-cal", 0, "tentative", 3).unwrap();
        apply_remote(
            &conn,
            &calendar,
            &super::super::Object {
                etag: "\"2b\"".into(),
                ics: at(2)
                    .ics
                    .replace("SUMMARY:Review (moved)", "SUMMARY:Review (again)"),
                ..at(2)
            },
        )
        .unwrap();
        assert_eq!(recorded(&conn).response, "tentative");
    }

    #[test]
    fn a_revision_linking_applies_goes_up_to_the_server() {
        let conn = memory();
        let calendar = calendar(&conn);
        conn.execute(
            "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
            [],
        )
        .unwrap();
        let answered = SERVER.replace(
            "END:VEVENT",
            "ATTENDEE;PARTSTAT=ACCEPTED:mailto:sam@example.org\r\nEND:VEVENT",
        );
        // The organizer's next revision is already in the mailbox.
        let revised = crate::calendar::parse_invite(
            &answered
                .replace("VERSION:2.0\r\n", "VERSION:2.0\r\nMETHOD:REQUEST\r\n")
                .replace(
                    "SUMMARY:Review (moved)",
                    "SUMMARY:Review (moved again)\r\nSEQUENCE:2",
                ),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages (account, folder, msg_id, uid, from_addr, thread_key, json)
             VALUES ('acct', 'INBOX', '7', 7, 'maya@example.com', 'msg:inv@x', ?1)",
            [serde_json::json!({ "message_id": "inv@x", "invite": revised }).to_string()],
        )
        .unwrap();
        let object = super::super::Object {
            url: "https://dav.example.com/cal/inv-cal.ics".into(),
            etag: "\"1\"".into(),
            ics: answered,
        };
        apply_remote(&conn, &calendar, &object).unwrap();
        let linked = db::all_events(&conn).unwrap().remove(0);
        assert_eq!(linked.title, "Review (moved again)");
        assert_eq!(
            store::object(&conn, &calendar.id, &object.url)
                .unwrap()
                .unwrap()
                .state,
            CHANGED
        );
    }

    #[test]
    fn a_revision_not_answered_yet_goes_up_still_asking() {
        let conn = memory();
        let calendar = calendar(&conn);
        conn.execute(
            "INSERT INTO accounts (id, email) VALUES ('acct', 'sam@example.org')",
            [],
        )
        .unwrap();
        let mut event = filed(&conn, &calendar);
        event.ics = SERVER.replace(
            "END:VEVENT",
            "SEQUENCE:2\r\nATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:sam@example.org\r\nEND:VEVENT",
        );
        db::save_event(&conn, &event).unwrap();
        let answer = |conn: &Connection| {
            let sent = outgoing(conn, &event.id).unwrap().unwrap();
            crate::calendar::events::server_answer(conn, "acct", &sent)
        };
        // Answered at the first revision; the second was applied unasked.
        db::record_invite_response(&conn, "acct", "inv-cal", 0, "tentative", 1).unwrap();
        assert_eq!(answer(&conn), None);
        // Answered at the second: the answer goes up.
        db::record_invite_response(&conn, "acct", "inv-cal", 0, "tentative", 2).unwrap();
        assert_eq!(answer(&conn), Some(crate::calendar::Response::Tentative));
    }

    #[test]
    fn taking_in_a_newer_revision_from_the_server_keeps_it() {
        let conn = memory();
        let calendar = calendar(&conn);
        let mut event = filed(&conn, &calendar);
        event.notes = "Bring slides".into();
        db::save_event(&conn, &event).unwrap();
        store::save_object(
            &conn,
            &DavObject {
                calendar: calendar.id.clone(),
                url: "https://dav.example.com/cal/inv-cal.ics".into(),
                local_id: event.id.clone(),
                state: CREATED.into(),
                ..Default::default()
            },
        )
        .unwrap();
        let object = super::super::Object {
            url: "https://dav.example.com/cal/0f3c.ics".into(),
            etag: "\"1\"".into(),
            ics: SERVER.replace(
                "SUMMARY:Review (moved)",
                "SUMMARY:Review (moved again)\r\nSEQUENCE:3",
            ),
        };
        apply_remote(&conn, &calendar, &object).unwrap();
        let taken = db::event(&conn, &event.id).unwrap().unwrap();
        assert_eq!(taken.title, "Review (moved again)");
        assert_eq!(taken.response, "tentative");
        assert_eq!(taken.notes, "Bring slides");
        assert!(taken.ics.contains("DESCRIPTION:Bring slides"));
    }

    #[test]
    fn an_unrelated_event_at_the_invitations_name_is_left_be() {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/cal/", listener.local_addr().unwrap());
        let client = Client::new(&base, "sam", "secret", None).unwrap();
        let conn = memory();
        let calendar = store::reconcile_calendars(
            &conn,
            "dav-1",
            &[Calendar {
                url: base.clone(),
                name: "Work".into(),
                ..Default::default()
            }],
        )
        .unwrap()
        .remove(0);
        let event = filed(&conn, &calendar);
        let url = format!("{base}inv-cal.ics");
        store::save_object(
            &conn,
            &DavObject {
                calendar: calendar.id.clone(),
                url: url.clone(),
                local_id: event.id.clone(),
                state: CREATED.into(),
                ..Default::default()
            },
        )
        .unwrap();
        let unrelated = SERVER.replace("UID:inv-cal", "UID:lunch");
        std::thread::spawn(move || {
            for (status, headers, body) in [
                ("412 Precondition Failed", "", String::new()),
                ("200 OK", "ETag: \"u1\"\r\n", unrelated),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                crate::test_support::read_http_request(&mut stream);
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        let pending = store::pending(&conn, &calendar.id).unwrap().remove(0);
        push_write(&conn, &client, &calendar, &pending, &mut HashSet::new()).unwrap();
        let kept = db::event(&conn, &event.id).unwrap().unwrap();
        assert_eq!(kept.calendar, "");
        assert!(kept.ics.contains("UID:inv-cal"));
        assert_eq!(db::all_events(&conn).unwrap().len(), 2);
        let row = store::object(&conn, &calendar.id, &url).unwrap().unwrap();
        assert_ne!(row.local_id, event.id);
        assert_eq!(row.state, "");
    }
}
