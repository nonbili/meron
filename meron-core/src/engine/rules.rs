//! Run the actions a sync or a manual rule run queued.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::*;
use crate::smtp;
use crate::store::{RuleAction, RuleCopy};
use anyhow::Context as _;

/// Small enough to finish well inside a sync's budget even on a server without
/// MOVE, which needs a few round trips per message.
const RULE_MOVE_CHUNK: usize = 50;

/// How much queued work one turn takes. What a turn finishes is off the queue, so
/// running out of time costs only the turn in hand; tag pushes, which share its
/// lock, aren't kept out of a long run; and stopping a run takes effect soon.
const RULE_RUN_TURN: usize = 25;

/// How long starting a run waits for a turn on its accounts to end.
const RULE_RUN_START_WAIT: Duration = Duration::from_secs(3);

/// How long downloading a message to copy may take. Well past a sync's budget,
/// which is why a sync leaves what it can't finish to a worker.
const RULE_COPY_BUDGET: Duration = Duration::from_secs(600);

/// Run a saved rule over mail already in the Inbox, or in Sent for a rule for
/// sent mail. Answers with how many
/// messages it took on once they are queued; the server work goes on in the
/// background, and whatever an interruption leaves is done by the next sync.
pub async fn run_rule_on_existing(engine: &Arc<Engine>, id: &str) -> anyhow::Result<usize> {
    run_rule_on_existing_if_current(engine, id, None, None).await
}

/// [`run_rule_on_existing`], refusing a rule changed since `expected`, and
/// with `only` taking no more than that.
pub async fn run_rule_on_existing_if_current(
    engine: &Arc<Engine>,
    id: &str,
    expected: Option<&store::Rule>,
    only: Option<&[store::RuleRunScope]>,
) -> anyhow::Result<usize> {
    // With every turn on these accounts out of the way: one mid-move would take a
    // message away from under what is queued here. In a set order, so that two
    // runs can't each hold what the other is waiting for.
    let (rule, mut accounts) = {
        let db = engine.db.lock().unwrap();
        let rule = match expected {
            Some(rule) => store::require_current_rule(&db, id, rule)?,
            None => store::saved_rule(&db, id)?,
        };
        let accounts = store::rule_accounts(&db, &rule)?;
        (rule, accounts)
    };
    accounts.sort();
    let mut turns = Vec::with_capacity(accounts.len());
    for account in &accounts {
        let turn = engine
            .tag_pushes
            .lock()
            .unwrap()
            .entry(account.clone())
            .or_default()
            .clone();
        // Within what a caller waits for an answer: late, it would be told this
        // failed and then have it run all the same.
        turns.push(
            tokio::time::timeout(RULE_RUN_START_WAIT, turn.lock_owned())
                .await
                .map_err(|_| anyhow::anyhow!("the account is busy with rules"))?,
        );
    }
    let queued = store::queue_existing_rule_checked(&engine.db.lock().unwrap(), &rule, only)?;
    drop(turns);
    let total = queued.iter().map(|(_, _, count)| count).sum();
    for (account, folder, _) in queued {
        // Tags are already saved, and a run of nothing else queues no turns.
        report_rule_progress(engine, &account, &folder);
        spawn_tag_push(engine, &account);
        spawn_rule_worker(engine, &account, &folder);
    }
    Ok(total)
}

/// Go through `folder`'s queued actions in the background, free of any sync's
/// deadline. One per mailbox: it takes up newly queued work as well, and a second
/// would spend another of the tries of whatever just failed for the first.
pub fn spawn_rule_worker(engine: &Arc<Engine>, account: &str, folder: &str) {
    let key = format!("{account}\n{folder}");
    if !engine.rule_workers.lock().unwrap().insert(key.clone()) {
        return;
    }
    let engine = engine.clone();
    let account = account.to_string();
    let folder = folder.to_string();
    tokio::spawn(async move {
        let mut tried = BTreeSet::new();
        loop {
            let before = tried.len();
            work_off_rule_actions(&engine, &account, &folder, &mut tried).await;
            engine.rule_workers.lock().unwrap().remove(&key);
            // A run that came along just now saw this worker and left it to it.
            // Not when this got nowhere, as on a paused account: that's for a
            // later sync, and going round again would only spin.
            if tried.len() == before
                || !has_untried_rule_actions(&engine, &account, &folder, &tried)
                || !engine.rule_workers.lock().unwrap().insert(key.clone())
            {
                break;
            }
        }
    });
}

/// Wake `folder`'s delayed rules when the next of them comes due. Its syncs
/// check them too, but a folder watched over IDLE syncs only when something
/// changes there, which can be hours after the delay is up. One timer per
/// folder, for the earliest time: when it fires it sets the next.
pub fn schedule_due_rules(engine: &Arc<Engine>, account: &str, folder: &str) {
    let now = store::now_unix();
    let due = match store::next_rule_due(&engine.db.lock().unwrap(), account, folder, now) {
        Ok(Some(due)) => due,
        Ok(None) => return,
        Err(err) => {
            crate::mlog!(
                crate::log::Level::Warn,
                "mail.rules",
                "account={account} folder={folder}: delayed rules not scheduled: {err:#}"
            );
            return;
        }
    };
    let key = format!("{account}\n{folder}");
    {
        let mut timers = engine.rule_timers.lock().unwrap();
        // One set for this time or sooner sets the next when it fires.
        if timers.get(&key).is_some_and(|set| *set <= due) {
            return;
        }
        timers.insert(key.clone(), due);
    }
    // Weak: a timer hours away must not keep an engine that is done alive.
    let weak = Arc::downgrade(engine);
    let account = account.to_string();
    let folder = folder.to_string();
    tokio::spawn(async move {
        // A second late, as a clock is due once it is a whole second past. In
        // steps against the wall clock, which goes on while the computer
        // sleeps and a timer may not.
        loop {
            let wait = due.saturating_sub(store::now_unix()).max(0) as u64 + 1;
            if wait <= 1 {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(wait.min(60))).await;
            // Gone with its engine, or replaced by a sooner timer.
            let current = weak
                .upgrade()
                .is_some_and(|engine| engine.rule_timers.lock().unwrap().get(&key) == Some(&due));
            if !current {
                return;
            }
        }
        let Some(engine) = weak.upgrade() else { return };
        {
            let mut timers = engine.rule_timers.lock().unwrap();
            // A sooner timer took over, and set this one's time again.
            if timers.get(&key) != Some(&due) {
                return;
            }
            timers.remove(&key);
        }
        // Not on a paused account, nor after a run that failed: those would
        // find the same deadline again, a second later. The next sync sets it.
        if run_due_rules(&engine, &account, &folder) {
            schedule_due_rules(&engine, &account, &folder);
        }
    });
}

/// What a sync does about delayed rules, without one: queue what is due, and
/// work it off, downloading first any bodies those rules read. Answers with
/// whether the rules were checked.
fn run_due_rules(engine: &Arc<Engine>, account: &str, folder: &str) -> bool {
    let uidvalidity = {
        let db = engine.db.lock().unwrap();
        if store::account_paused(&db, account).unwrap_or(true) {
            return false;
        }
        let Some((uidvalidity, _)) = store::get_folder_state(&db, account, folder).ok().flatten()
        else {
            return false;
        };
        if let Err(err) =
            store::apply_due_rules(&db, account, folder, uidvalidity, store::now_unix())
        {
            crate::mlog!(
                crate::log::Level::Warn,
                "mail.rules",
                "account={account} folder={folder}: delayed rules skipped: {err:#}"
            );
            return false;
        }
        uidvalidity
    };
    if store::has_pending_tags(&engine.db.lock().unwrap(), account).unwrap_or(false) {
        spawn_tag_push(engine, account);
    }
    // Tags a rule added are already saved, with no worker to say so.
    report_rule_progress(engine, account, folder);
    spawn_rule_worker(engine, account, folder);
    spawn_rule_body_backlog(engine, account, folder, uidvalidity);
    true
}

fn report_rule_progress(engine: &Engine, account: &str, folder: &str) {
    if let Some(report) = engine.rule_progress.get() {
        report(account, folder);
    }
}

fn has_untried_rule_actions(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    tried: &BTreeSet<(u32, i64)>,
) -> bool {
    store::pending_rule_actions(&engine.db.lock().unwrap(), account, folder).is_ok_and(|actions| {
        actions
            .iter()
            .any(|action| !tried.contains(&(action.uid, action.run)))
    })
}

async fn work_off_rule_actions(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    tried: &mut BTreeSet<(u32, i64)>,
) {
    let mut silenced = BTreeSet::new();
    let after_turn = || report_rule_progress(engine, account, folder);
    if let Err(err) =
        run_rule_turns(engine, account, folder, tried, &mut silenced, &after_turn).await
    {
        crate::mlog!(
            crate::log::Level::Warn,
            "mail.rules",
            "account={account}: rule run: {err:#}"
        );
    }
}

/// Queued actions that want the same things done, moves after the rest, each set
/// able to fail alone: a deleted destination must not use up the tries of mail
/// bound elsewhere.
fn rule_action_batches(actions: Vec<RuleAction>) -> Vec<Vec<RuleAction>> {
    let mut batches: BTreeMap<_, Vec<RuleAction>> = BTreeMap::new();
    for action in actions {
        let plan = (
            // Last: runs can overlap on a message, and once it has moved, its UID
            // here no longer reaches it.
            action.trash || !action.target.is_empty(),
            action.mark_read,
            action.star,
            action.trash,
            action.target.clone(),
            action.copies.clone(),
            action.forwards.clone(),
            action.run,
        );
        batches.entry(plan).or_default().push(action);
    }
    batches.into_values().collect()
}

/// What of `actions`, in UID order, one turn takes: up to [`RULE_RUN_TURN`]
/// messages, but a message to copy or forward alone, as it means downloading all
/// of it and what is done must outlast the time running out. Never between two
/// runs' work on one message, which has an order to keep.
fn one_turn(mut actions: Vec<RuleAction>) -> Vec<RuleAction> {
    let copying = actions
        .iter()
        .position(|action| !action.copies.is_empty() || !action.forwards.is_empty());
    let last = match copying {
        Some(0) => 0,
        Some(at) => (at - 1).min(RULE_RUN_TURN - 1),
        None => RULE_RUN_TURN - 1,
    };
    if let Some(last) = actions.get(last).map(|action| action.uid) {
        actions.retain(|action| action.uid <= last);
    }
    actions
}

/// Move batches earliest run first, as the first move of a message is the one
/// that counts, and what it is mustn't depend on what else a run wants done.
fn in_queue_order(mut batches: Vec<Vec<RuleAction>>) -> Vec<Vec<RuleAction>> {
    batches.sort_by_key(|batch| batch.first().map_or(0, |action| action.run.unsigned_abs()));
    batches
}

/// What of `batch` can go ahead, given the messages that have work left in this
/// turn: a move takes a message out of reach of whatever else is queued for its
/// UID here, so it waits, untried, until that work is done or given up on.
fn ready_actions(batch: Vec<RuleAction>, unfinished: &BTreeSet<u32>) -> Vec<RuleAction> {
    batch
        .into_iter()
        .filter(|action| !action.moves() || !unfinished.contains(&action.uid))
        .collect()
}

/// Bodies of new mail a sync downloads before it answers, for rules that act
/// on arrival: what they do decides whether the mail notifies. More wait for
/// the next sync.
const RULE_ARRIVAL_BODIES_MAX: usize = 20;
const RULE_ARRIVAL_BODIES_BUDGET: std::time::Duration = std::time::Duration::from_secs(20);

/// Bodies downloaded in the background for the other rules waiting on one, as
/// for a backlog of older mail an age rule reaches.
const RULE_BACKLOG_BODIES_MAX: usize = 50;
const RULE_BACKLOG_BODIES_BUDGET: std::time::Duration = std::time::Duration::from_secs(60);

/// A rule that reads the body checks a message once its body is here. Download
/// the bodies of `arrived` mail that rules acting on arrival wait on, as the
/// background prefetch may not get to them (or not soon), and check those
/// rules: what they do decides whether the mail notifies. What doesn't come
/// through is left to [`spawn_rule_body_backlog`].
pub async fn check_rule_bodies(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    uidvalidity: u32,
    arrived: &[u32],
) {
    if arrived.is_empty() {
        return;
    }
    download_rule_bodies(
        engine,
        account,
        folder,
        uidvalidity,
        Some(arrived),
        RULE_ARRIVAL_BODIES_MAX,
        RULE_ARRIVAL_BODIES_BUDGET,
    )
    .await;
}

/// [`check_rule_bodies`] for the rest, in the background, so that a backlog an
/// age rule reaches, or a body that keeps failing, doesn't hold up a sync.
pub fn spawn_rule_body_backlog(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    uidvalidity: u32,
) {
    let key = format!("bodies\n{account}\n{folder}");
    if !engine.rule_workers.lock().unwrap().insert(key.clone()) {
        return;
    }
    let engine = engine.clone();
    let account = account.to_string();
    let folder = folder.to_string();
    tokio::spawn(async move {
        let waiting = |engine: &Arc<Engine>| {
            store::rule_body_waiting_uids(
                &engine.db.lock().unwrap(),
                &account,
                &folder,
                store::now_unix(),
                usize::MAX,
                false,
            )
            .unwrap_or_default()
            .into_iter()
            .collect::<std::collections::HashSet<u32>>()
        };
        // One try each across the batches, as in a sync: what fails waits for
        // a later one rather than use up its tries here.
        let mut tried = BTreeSet::new();
        let mut last = waiting(&engine);
        // A batch at a time while each gets somewhere, the mail that came due
        // meanwhile included: bodies that keep failing must not spin.
        loop {
            if engine.is_paused(&account) {
                break;
            }
            let before = waiting(&engine);
            if !download_rule_bodies(
                &engine,
                &account,
                &folder,
                uidvalidity,
                None,
                RULE_BACKLOG_BODIES_MAX,
                RULE_BACKLOG_BODIES_BUDGET,
            )
            .await
            {
                break;
            }
            // What this batch's rules did goes out before the next batch.
            if store::has_pending_tags(&engine.db.lock().unwrap(), &account).unwrap_or(false) {
                spawn_tag_push(&engine, &account);
            }
            report_rule_progress(&engine, &account, &folder);
            work_off_rule_actions(&engine, &account, &folder, &mut tried).await;
            // Going on while a batch got somewhere, or more came due meanwhile:
            // each round either shrinks the list or meets new mail once.
            let after = waiting(&engine);
            let progress = before.iter().any(|uid| !after.contains(uid));
            let newly_due = after.iter().any(|uid| !before.contains(uid));
            last = after;
            if last.is_empty() || !(progress || newly_due) {
                break;
            }
        }
        engine.rule_workers.lock().unwrap().remove(&key);
        // Mail that came due as this was finishing found it still running.
        if !engine.is_paused(&account) && waiting(&engine).iter().any(|uid| !last.contains(uid)) {
            spawn_rule_body_backlog(&engine, &account, &folder, uidvalidity);
        }
    });
}

/// Download the bodies rules wait on in `folder`, only those of `arrived` mail
/// for rules acting on arrival when given, and check those rules. Answers with
/// whether there was anything to download.
async fn download_rule_bodies(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    uidvalidity: u32,
    arrived: Option<&[u32]>,
    limit: usize,
    budget: std::time::Duration,
) -> bool {
    let waiting = store::rule_body_waiting_uids(
        &engine.db.lock().unwrap(),
        account,
        folder,
        store::now_unix(),
        limit,
        arrived.is_some(),
    )
    .map(|waiting| match arrived {
        Some(arrived) => waiting
            .into_iter()
            .filter(|uid| arrived.contains(uid))
            .collect(),
        None => waiting,
    });
    let waiting: Vec<u32> = match waiting {
        // The prefetch may have brought the bodies meanwhile: new mail is
        // still checked before the sync answers.
        Ok(waiting) if waiting.is_empty() && arrived.is_none() => return false,
        Ok(waiting) => waiting,
        Err(err) => {
            crate::mlog!(
                crate::log::Level::Warn,
                "mail.rules",
                "account={account} folder={folder}: bodies for rules skipped: {err:#}"
            );
            return false;
        }
    };
    // A mailbox recreated since its sync: these UIDs may be other mail now.
    let current = |engine: &Arc<Engine>| {
        store::get_folder_state(&engine.db.lock().unwrap(), account, folder)
            .ok()
            .flatten()
            .is_some_and(|(validity, _)| validity == uidvalidity)
    };
    if !current(engine) {
        return false;
    }
    let fetched = if waiting.is_empty() {
        Ok(Ok(0))
    } else {
        tokio::time::timeout(
            budget,
            fetch_bodies_for_uids(engine, account, folder, &waiting, engine.host.media_root()),
        )
        .await
    };
    if let Some(err) = match fetched {
        Ok(Ok(_)) => None,
        Ok(Err(err)) => Some(format!("{err:#}")),
        Err(_) => Some("timed out".to_string()),
    } {
        crate::mlog!(
            crate::log::Level::Warn,
            "mail.rules",
            "account={account} folder={folder}: bodies for rules not downloaded: {err}"
        );
    }
    if !current(engine) {
        return false;
    }
    // Whatever did arrive is checked now, the rest on a later sync.
    if let Err(err) = store::apply_due_rules(
        &engine.db.lock().unwrap(),
        account,
        folder,
        uidvalidity,
        store::now_unix(),
    ) {
        crate::mlog!(
            crate::log::Level::Warn,
            "mail.rules",
            "account={account} folder={folder}: rules waiting on bodies skipped: {err:#}"
        );
    }
    schedule_due_rules(engine, account, folder);
    true
}

/// Carry out the queued rule actions of `folder`, adding the UIDs that no longer
/// need a notification to `silenced` as each is done, so a caller that gives up
/// waiting still knows. Every step is safe to repeat, so what fails stays queued
/// for the next sync.
pub async fn run_rule_actions(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    silenced: &mut BTreeSet<u32>,
) -> anyhow::Result<()> {
    let mut tried = BTreeSet::new();
    run_rule_turns(engine, account, folder, &mut tried, silenced, &|| {}).await
}

/// Turn after turn until everything queued has had its try. One each: tries used
/// up back to back wouldn't outlast even a short outage, so what fails waits for
/// the next sync, without holding up mail behind it.
async fn run_rule_turns(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    tried: &mut BTreeSet<(u32, i64)>,
    silenced: &mut BTreeSet<u32>,
    after_turn: &(dyn Fn() + Sync),
) -> anyhow::Result<()> {
    while run_rule_turn(engine, account, folder, tried, silenced).await? {
        after_turn();
    }
    Ok(())
}

/// The work of [`RULE_RUN_TURN`] queued messages not `tried` yet. Answers with
/// whether there was any.
async fn run_rule_turn(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    tried: &mut BTreeSet<(u32, i64)>,
    silenced: &mut BTreeSet<u32>,
) -> anyhow::Result<bool> {
    {
        let db = engine.db.lock().unwrap();
        if store::account_paused(&db, account)?
            || store::pending_rule_actions(&db, account, folder)?
                .iter()
                .all(|action| tried.contains(&(action.uid, action.run)))
        {
            return Ok(false);
        }
    }
    // Before a move: tags go to the copy they were saved on.
    if let Err(err) = push_pending_tags(engine, account).await {
        crate::mlog!(
            crate::log::Level::Warn,
            "mail.rules",
            "account={account}: tag push failed: {err:#}"
        );
    }
    let turn = engine
        .tag_pushes
        .lock()
        .unwrap()
        .entry(account.to_string())
        .or_default()
        .clone();
    let _turn = turn.lock().await;

    let mut actions = store::pending_rule_actions(&engine.db.lock().unwrap(), account, folder)?;
    actions.retain(|action| !tried.contains(&(action.uid, action.run)));
    let actions = one_turn(actions);
    tried.extend(actions.iter().map(|action| (action.uid, action.run)));
    // The server's word, not the cache's: UIDs mean nothing past their
    // UIDVALIDITY, and acting on them could read, move or bin other mail.
    let validity = engine
        .with_write_session(account, |session| {
            let folder = folder.to_string();
            Box::pin(async move { imap::folder_uidvalidity(session, &folder).await })
        })
        .await?;
    let (current, stale): (Vec<_>, Vec<_>) = actions
        .into_iter()
        .partition(|action| action.uidvalidity == validity);
    let uids_of = |actions: &[RuleAction]| actions.iter().map(|a| a.uid).collect::<Vec<_>>();
    for action in &stale {
        store::finish_rule_actions(
            &engine.db.lock().unwrap(),
            account,
            folder,
            &[action.uid],
            action.run,
        )?;
    }
    // In passes, as runs can overlap on a message: every run's flags, so that
    // copies carry them, then every copy, then the moves that take it out of
    // reach of the rest.
    let seen: BTreeSet<(u32, i64)> = current.iter().map(|it| (it.uid, it.run)).collect();
    let mut unfinished = BTreeSet::new();
    let mut marked = Vec::new();
    for batch in rule_action_batches(current) {
        let run = batch.first().map_or(0, |action| action.run);
        match mark_rule_mail(engine, account, folder, &batch, silenced).await {
            Ok(()) => marked.push(batch),
            Err(err) => {
                unfinished.extend(uids_of(&batch));
                fail_batch(engine, account, folder, &batch, run, &err)?;
            }
        }
    }
    let mut moving = Vec::new();
    let mut moved = BTreeSet::new();
    // Keep each local move destination in place from the archive write until
    // the server move later in this turn.
    let mut archive_moves = Vec::new();
    for batch in marked {
        // A copy takes the flags the message has now, and can't be revisited.
        let mut batch: Vec<_> = batch
            .into_iter()
            .filter(|action| action.copies.is_empty() || !unfinished.contains(&action.uid))
            .collect();
        let run = batch.first().map_or(0, |action| action.run);
        let copied =
            match copy_batch(engine, account, folder, &batch, run, &mut archive_moves).await {
                Ok(mut gone) => {
                    batch.retain(|action| !gone.contains(&action.uid));
                    forward_batch(engine, account, folder, &batch, run)
                        .await
                        .map(|missing| {
                            gone.extend(missing);
                            gone
                        })
                }
                Err(err) => Err(err),
            };
        match copied {
            Ok(gone) => {
                batch.retain(|action| !gone.contains(&action.uid));
                if batch.iter().any(RuleAction::moves) {
                    moving.push(batch);
                } else {
                    finish_batch(engine, account, folder, &batch, run)?;
                }
            }
            Err(err) => {
                unfinished.extend(uids_of(&batch));
                fail_batch(engine, account, folder, &batch, run, &err)?;
            }
        }
    }
    for batch in in_queue_order(moving) {
        // Work queued since this turn began has had no chance to run yet.
        unfinished.extend(
            store::pending_rule_actions(&engine.db.lock().unwrap(), account, folder)?
                .into_iter()
                .filter(|action| !seen.contains(&(action.uid, action.run)))
                .map(|action| action.uid),
        );
        let batch = ready_actions(batch, &unfinished);
        let Some(run) = batch.first().map(|action| action.run) else {
            continue;
        };
        // A message can only go to one place, and the first move decides.
        let (lost, batch): (Vec<_>, Vec<_>) = batch
            .into_iter()
            .partition(|action| moved.contains(&action.uid));
        store::log_rule_lost_moves(&engine.db.lock().unwrap(), account, &lost)?;
        finish_batch(engine, account, folder, &lost, run)?;
        match move_batch(engine, account, folder, &batch, run, silenced).await {
            Ok(()) => {
                moved.extend(uids_of(&batch));
                finish_batch(engine, account, folder, &batch, run)?;
            }
            Err(err) => {
                unfinished.extend(uids_of(&batch));
                fail_batch(engine, account, folder, &batch, run, &err)?;
            }
        }
    }
    Ok(true)
}

fn finish_batch(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    batch: &[RuleAction],
    run: i64,
) -> anyhow::Result<()> {
    let uids: Vec<u32> = batch.iter().map(|action| action.uid).collect();
    store::finish_rule_actions(&engine.db.lock().unwrap(), account, folder, &uids, run)
}

fn fail_batch(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    batch: &[RuleAction],
    run: i64,
    err: &anyhow::Error,
) -> anyhow::Result<()> {
    let uids: Vec<u32> = batch.iter().map(|action| action.uid).collect();
    let dropped = store::retry_rule_actions(
        &engine.db.lock().unwrap(),
        account,
        folder,
        &uids,
        run,
        &format!("{err:#}"),
    )?;
    crate::mlog!(
        crate::log::Level::Warn,
        "mail.rules",
        "account={account} folder={folder}: rule actions failed, {dropped} given up: {err:#}"
    );
    Ok(())
}

async fn mark_rule_mail(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    actions: &[RuleAction],
    silenced: &mut BTreeSet<u32>,
) -> anyhow::Result<()> {
    let picked = |wanted: fn(&RuleAction) -> bool| -> Vec<u32> {
        actions
            .iter()
            .filter(|action| wanted(action))
            .map(|action| action.uid)
            .collect()
    };
    // Flags first: a moved message has a new UID here that the queue doesn't know.
    let read = picked(|action| action.mark_read);
    if !read.is_empty() {
        let targets = BTreeMap::from([(folder.to_string(), read.clone())]);
        engine.store_seen_by_folder(account, &targets, true).await?;
        {
            let db = engine.db.lock().unwrap();
            for uid in &read {
                store::update_message_seen(&db, account, folder, *uid, true)?;
            }
        }
        silenced.extend(read);
        // Read now: rules acting a while after that start counting.
        schedule_due_rules(engine, account, folder);
    }
    let starred = picked(|action| action.star);
    if !starred.is_empty() {
        let targets = BTreeMap::from([(folder.to_string(), starred)]);
        mark_starred_copies(engine, account, &targets, true).await?;
    }

    Ok(())
}

/// The copies of `actions`, all of `run`. Before any move: only here does the
/// queue's UID still mean this message. Answers with the messages found gone from
/// here, whose work is over, so none of it goes on to the move.
async fn copy_batch<'a>(
    engine: &'a Arc<Engine>,
    account: &str,
    folder: &str,
    actions: &[RuleAction],
    run: i64,
    archive_moves: &mut Vec<ArchiveTransfer<'a>>,
) -> anyhow::Result<BTreeSet<u32>> {
    let mut gone = BTreeSet::new();
    let mut failure = None;
    let mut copies: BTreeMap<&RuleCopy, Vec<u32>> = BTreeMap::new();
    for action in actions {
        for copy in &action.copies {
            copies.entry(copy).or_default().push(action.uid);
        }
    }
    let moving = actions.iter().any(RuleAction::moves);
    for (copy, uids) in copies {
        if moving && store::is_local_account(&copy.account) {
            let reservation = store::normalize_local_folder_name(&copy.folder)
                .and_then(|target| engine.archive_transfers.move_into(&target));
            match reservation {
                Ok(guard) => archive_moves.push(guard),
                Err(err) => {
                    failure = Some(err);
                    continue;
                }
            }
        }
        // Each on its own: a bad destination mustn't cost the good ones the mail.
        match copy_rule_mail(engine, account, folder, copy, &uids, run).await {
            Ok(missing) => gone.extend(missing),
            Err(err) => failure = Some(err),
        }
    }
    let finished: Vec<u32> = gone.iter().copied().collect();
    store::finish_rule_actions(&engine.db.lock().unwrap(), account, folder, &finished, run)?;
    failure.map_or(Ok(gone), Err)
}

/// The forwards of `actions`, all of `run`, after their copies and before any
/// move: only here does the queue's UID still mean this message. Each forward
/// is struck off the queue once it is out, so a failure after it, of another
/// forward or a move, doesn't send it twice. Answers with the messages found
/// gone from here, whose work is over.
async fn forward_batch(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    actions: &[RuleAction],
    run: i64,
) -> anyhow::Result<BTreeSet<u32>> {
    let mut gone = BTreeSet::new();
    let mut failure = None;
    for action in actions.iter().filter(|action| !action.forwards.is_empty()) {
        match forward_rule_mail(engine, account, folder, action, run).await {
            Ok(true) => {}
            Ok(false) => {
                gone.insert(action.uid);
            }
            // Each on its own: one refused recipient mustn't hold back the rest.
            Err(err) => failure = Some(err),
        }
    }
    let finished: Vec<u32> = gone.iter().copied().collect();
    store::finish_rule_actions(&engine.db.lock().unwrap(), account, folder, &finished, run)?;
    failure.map_or(Ok(gone), Err)
}

/// Forward one message for a rule, from the address its account sends from,
/// and strike the forward off `run`'s queue. Answers false when the message is
/// gone from here. A forward a rule made is never forwarded again, so that
/// rules forwarding to each other can't loop.
async fn forward_rule_mail(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    action: &RuleAction,
    run: i64,
) -> anyhow::Result<bool> {
    let slot = RuleForwardSlot::acquire(engine, account, folder, action.uid, run).await;
    {
        let db = engine.db.lock().unwrap();
        if !crate::sync::can_forward(&db)? {
            store::finish_rule_forward(&db, account, folder, action.uid, run)?;
            return Ok(true);
        }
        // A send that was in flight when the slot was taken may have finished it.
        if !store::rule_forward_pending(&db, account, folder, action.uid, run)? {
            return Ok(true);
        }
    }
    let mut messages = engine
        .with_transfer_session(account, RULE_COPY_BUDGET, |session| {
            let folder = folder.to_string();
            let uid = action.uid;
            Box::pin(
                async move { imap::fetch_raw_messages_for_copy(session, &folder, &[uid]).await },
            )
        })
        .await?;
    let Some(message) = messages.pop() else {
        return Ok(false);
    };
    if smtp::is_rule_forward(&message.raw) {
        crate::mlog!(
            crate::log::Level::Info,
            "mail.rules",
            "account={account}: not forwarding uid {}, a rule's forward itself",
            action.uid
        );
        store::finish_rule_forward(&engine.db.lock().unwrap(), account, folder, action.uid, run)?;
        return Ok(true);
    }
    let creds = engine.ensure_valid_creds(account).await?;
    let (from, sender_name) =
        store::resolve_send_from(&engine.db.lock().unwrap(), account, &creds.user, "")?;
    let to = action.forwards.join(", ");
    // Detached, so the send and striking it off the queue can't come apart: a
    // sync that runs out of time drops this future, and a slow server (GMX
    // takes its time over the end of DATA) may have the message by then. A
    // forward still queued would go out again. The slot goes with the send,
    // so a retry meanwhile waits for it and then finds the forward done.
    let engine = engine.clone();
    let (account, folder, uid) = (account.to_string(), folder.to_string(), action.uid);
    tokio::spawn(async move {
        let _slot = slot;
        if !crate::sync::can_forward(&engine.db.lock().unwrap())? {
            store::finish_rule_forward(&engine.db.lock().unwrap(), &account, &folder, uid, run)?;
            return Ok(());
        }
        report_forwarding(&engine, async {
            let raw =
                smtp::send_rule_forward(&creds, &from, &sender_name, &to, &message.raw).await?;
            store::finish_rule_forward(&engine.db.lock().unwrap(), &account, &folder, uid, run)?;
            // Out already: filing it can't be what fails the forward, or a retry
            // would send it again.
            if let Err(err) = append_to_sent(&engine, &account, &raw).await {
                crate::mlog!(
                    crate::log::Level::Warn,
                    "mail.rules",
                    "account={account}: couldn't file a rule's forward in Sent: {err:#}"
                );
            }
            anyhow::Ok(())
        })
        .await
    })
    .await
    .context("rule forward")??;
    Ok(true)
}

/// Runs `forward`, a rule's forward from its first byte sent, telling the host
/// before and after, however it ends ([`Engine::rule_forwarding`]).
async fn report_forwarding<T>(engine: &Engine, forward: impl Future<Output = T>) -> T {
    let Some(report) = engine.rule_forwarding.get() else {
        return forward.await;
    };
    report(true).await;
    let result = forward.await;
    report(false).await;
    result
}

/// Holds [`Engine::rule_forwards`]' lock for one forward, and forgets the
/// entry once nobody holds or waits on it.
struct RuleForwardSlot {
    engine: Arc<Engine>,
    key: String,
    guard: Option<tokio::sync::OwnedMutexGuard<()>>,
}

impl RuleForwardSlot {
    async fn acquire(
        engine: &Arc<Engine>,
        account: &str,
        folder: &str,
        uid: u32,
        run: i64,
    ) -> Self {
        let key = format!("{account}\n{folder}\n{uid}\n{run}");
        let lock = {
            let mut slots = engine.rule_forwards.lock().unwrap();
            let (lock, users) = slots.entry(key.clone()).or_default();
            *users += 1;
            lock.clone()
        };
        // Counted from here, so a wait cut short still gives up its place.
        let mut slot = RuleForwardSlot {
            engine: engine.clone(),
            key,
            guard: None,
        };
        slot.guard = Some(lock.lock_owned().await);
        slot
    }
}

impl Drop for RuleForwardSlot {
    fn drop(&mut self) {
        let mut slots = self.engine.rule_forwards.lock().unwrap();
        drop(self.guard.take());
        // Anyone else still counted needs the entry, or a newcomer would get a
        // lock of its own and send alongside them.
        if let Some((_, users)) = slots.get_mut(&self.key) {
            *users -= 1;
            if *users == 0 {
                slots.remove(&self.key);
            }
        }
    }
}

/// The moves of `actions`, all of `run`.
async fn move_batch(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    actions: &[RuleAction],
    run: i64,
    silenced: &mut BTreeSet<u32>,
) -> anyhow::Result<()> {
    let mut moves: BTreeMap<&str, Vec<u32>> = BTreeMap::new();
    for action in actions.iter().filter(|action| !action.target.is_empty()) {
        moves.entry(&action.target).or_default().push(action.uid);
    }
    for (target, uids) in moves {
        move_rule_mail(engine, account, folder, target, &uids, run, silenced).await?;
    }

    let trashed: Vec<u32> = actions
        .iter()
        .filter(|action| action.trash)
        .map(|action| action.uid)
        .collect();
    if !trashed.is_empty() {
        let trash = engine
            .with_write_session(account, |session| {
                Box::pin(async move { imap::find_trash_folder(session).await })
            })
            .await?
            .ok_or_else(|| anyhow::anyhow!("Trash folder not found for this account"))?;
        move_rule_mail(engine, account, folder, &trash, &trashed, run, silenced).await?;
    }
    Ok(())
}

/// Copy mail for a rule. The target is asked first, on every try: the answer to
/// an earlier APPEND may have been lost, the rule may have run before, and an
/// earlier copy may be gone again by the time a failed move is retried, which is
/// why the queue keeps a copy until all of its action is done. Like a move, this
/// leaves the target for its own sync to read. Another client may have taken a
/// message away meanwhile: it is answered with, not failed on, so the rest go on.
/// The copy a move to another account leaves ([`RuleCopy::verify`]) is read
/// back from the target before the source can go, so an APPEND the server
/// answered but didn't keep as sent fails here, with the source still in place.
/// One the target took once isn't saved again while it holds anything with
/// that Message-ID, so a server that changes what it keeps fails the move on
/// every try rather than gain a copy each time.
async fn copy_rule_mail(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    copy: &RuleCopy,
    uids: &[u32],
    run: i64,
) -> anyhow::Result<BTreeSet<u32>> {
    let (verify, taken_before) = (copy.verify, copy.appended);
    let mut gone = BTreeSet::new();
    for chunk in uids.chunks(RULE_MOVE_CHUNK) {
        let messages = engine
            .with_transfer_session(account, RULE_COPY_BUDGET, |session| {
                let folder = folder.to_string();
                let uids = chunk.to_vec();
                Box::pin(
                    async move { imap::fetch_raw_messages_for_copy(session, &folder, &uids).await },
                )
            })
            .await?;
        let fetched: BTreeSet<u32> = messages.iter().map(|message| message.uid).collect();
        gone.extend(chunk.iter().filter(|uid| !fetched.contains(uid)));
        if store::is_local_account(&copy.account) {
            if !messages.is_empty() {
                let target = store::normalize_local_folder_name(&copy.folder)?;
                let archive = engine.host.local_archive(engine)?;
                archive_server_messages(engine, &archive, account, folder, &target, messages)
                    .await?;
                report_rule_progress(engine, store::LOCAL_ACCOUNT_ID, &target);
            }
            continue;
        }
        {
            let db = engine.db.lock().unwrap();
            let copies = BTreeMap::from([(folder.to_string(), chunk.to_vec())]);
            let tags = store::carried_tags(&db, account, &copies)?;
            store::apply_carried_tags(&db, &copy.account, tags, true)?;
        }
        let ids: BTreeMap<u32, String> = {
            let db = engine.db.lock().unwrap();
            let ids = store::cached_message_ids(&db, account, folder, chunk)?;
            chunk
                .iter()
                .copied()
                .zip(ids.into_iter().map(Option::unwrap_or_default))
                .collect()
        };
        // Other accounts may be copying the same message here right now: asking
        // the target and answering it have to be one step.
        let turn = engine
            .tag_pushes
            .lock()
            .unwrap()
            .entry(format!("rule-copy:{}", copy.account))
            .or_default()
            .clone();
        for message in &messages {
            let id = ids.get(&message.uid).cloned().unwrap_or_default();
            let _turn = turn.lock().await;
            let appended = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let outcome = engine
                .with_write_session(&copy.account, |session| {
                    let target = copy.folder.clone();
                    let message = message.clone();
                    let id = id.clone();
                    let appended = appended.clone();
                    Box::pin(async move {
                        // Without a Message-ID the copy can't be found again: rules
                        // never move such mail, but should one come here, keep it,
                        // before a copy each try leaves behind.
                        anyhow::ensure!(
                            !verify || !id.is_empty(),
                            "this message has no Message-ID, so its copy in {target} can't be \
                             checked, and the original was kept"
                        );
                        if !id.is_empty()
                            && imap::folder_holds_message(session, &target, &id, &message).await?
                        {
                            return Ok(());
                        }
                        anyhow::ensure!(
                            !(verify
                                && taken_before
                                && imap::folder_has_message_id(session, &target, &id).await?),
                            "the copy in {target} is not the message as sent, so the original \
                             was kept"
                        );
                        // Noted before the APPEND, whose answer can be lost after the
                        // target has kept it.
                        appended.store(true, std::sync::atomic::Ordering::Relaxed);
                        imap::append_copied_message(session, &target, &message).await?;
                        anyhow::ensure!(
                            !verify
                                || imap::folder_holds_message(session, &target, &id, &message)
                                    .await?,
                            "the copy in {target} could not be found after saving it, so the \
                             original was kept"
                        );
                        Ok(())
                    })
                })
                .await;
            // Kept even when the APPEND or read-back fails, so a retry looks first.
            if verify && appended.load(std::sync::atomic::Ordering::Relaxed) {
                store::note_rule_copy_appended(
                    &engine.db.lock().unwrap(),
                    account,
                    folder,
                    &[message.uid],
                    run,
                    copy,
                )?;
            }
            outcome?;
        }
    }
    Ok(gone)
}

/// Move mail for a rule, repeatably and a few at a time: what each step did is
/// recorded before the next, so running out of time keeps it, and a later sync
/// finds that mail gone from here and carries on with the rest.
async fn move_rule_mail(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    target: &str,
    uids: &[u32],
    run: i64,
    silenced: &mut BTreeSet<u32>,
) -> anyhow::Result<()> {
    for chunk in uids.chunks(RULE_MOVE_CHUNK) {
        move_rule_chunk(engine, account, folder, target, chunk, run, silenced).await?;
    }
    Ok(())
}

/// One step of [`move_rule_mail`]. Unlike a move the user asked for, this leaves
/// `target` for its own sync to read: refreshing it here would swallow mail that
/// has just arrived there, before its rules and notifications ran.
async fn move_rule_chunk(
    engine: &Arc<Engine>,
    account: &str,
    folder: &str,
    target: &str,
    uids: &[u32],
    run: i64,
    silenced: &mut BTreeSet<u32>,
) -> anyhow::Result<()> {
    let cached = store::cached_message_ids(&engine.db.lock().unwrap(), account, folder, uids)?;
    // One message gone unreadable must not hold the others back.
    let known: Vec<String> = cached
        .iter()
        .map(|id| id.clone().unwrap_or_default())
        .collect();
    let ids = moved_message_ids(engine, account, folder, uids, cached)
        .await
        .unwrap_or(known);
    let outcome = engine
        .with_write_session(account, |session| {
            let folder = folder.to_string();
            let target = target.to_string();
            let uids = uids.to_vec();
            let ids = ids.clone();
            Box::pin(async move {
                imap::move_to_folder_once(session, &folder, &target, &uids, &ids).await
            })
        })
        .await?;
    {
        // The queue too: a retry of the rest must not look for these here.
        let db = engine.db.lock().unwrap();
        store::delete_messages_by_uid(&db, account, folder, &outcome.moved)?;
        store::finish_rule_actions(&db, account, folder, &outcome.moved, run)?;
    }
    silenced.extend(outcome.moved);
    outcome.failed.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory_engine() -> Arc<Engine> {
        struct Host;
        impl EngineHost for Host {
            fn open_db(&self) -> anyhow::Result<rusqlite::Connection> {
                crate::store::open_at(":memory:")
            }
            fn apply_secret(&self, _: &rusqlite::Connection, _: &str, _: &mut imap::Creds) {}
            fn store_secret(
                &self,
                _: &rusqlite::Connection,
                _: &str,
                _: &crate::secrets::Secrets,
            ) -> anyhow::Result<()> {
                Ok(())
            }
        }
        Arc::new(Engine::new(Box::new(Host)).unwrap())
    }

    #[tokio::test]
    async fn a_forward_is_pending_until_struck_off() {
        let engine = memory_engine();
        let db = engine.db.lock().unwrap();
        db.execute(
            "INSERT INTO rule_actions
               (account, folder, uid, uidvalidity, mark_read, star, trash, target, copies,
                rule_ids, run, attempts, forwards)
             VALUES ('acc', 'INBOX', 7, 1, 0, 0, 0, '', '[]', '[]', 3, 0, '[\"to@example.com\"]')",
            [],
        )
        .unwrap();
        assert!(store::rule_forward_pending(&db, "acc", "INBOX", 7, 3).unwrap());
        assert!(!store::rule_forward_pending(&db, "acc", "INBOX", 7, 4).unwrap());
        assert!(!store::rule_forward_pending(&db, "acc", "INBOX", 8, 3).unwrap());
        store::finish_rule_forward(&db, "acc", "INBOX", 7, 3).unwrap();
        assert!(!store::rule_forward_pending(&db, "acc", "INBOX", 7, 3).unwrap());
    }

    #[tokio::test]
    async fn another_device_strikes_off_only_the_forward() {
        let engine = memory_engine();
        {
            let mut replica =
                crate::sync::Replica::new("this-device", crate::sync::Platform::Mobile).unwrap();
            replica
                .sync(
                    &engine.db,
                    engine.host.as_ref(),
                    &mut crate::sync::MemoryStore::default(),
                    &crate::sync::Choices::default(),
                    1,
                )
                .unwrap();
            let db = engine.db.lock().unwrap();
            store::setting_set(&db, "forwarding_device", &serde_json::json!("other-device"))
                .unwrap();
            db.execute(
                r#"INSERT INTO rule_actions
                   (account, folder, uid, uidvalidity, mark_read, star, trash, target, copies,
                    rule_ids, run, attempts, forwards)
                 VALUES ('acc', 'INBOX', 7, 1, 0, 0, 1, '', '[]', '[]', 3, 0, '["to@example.test"]')"#,
                [],
            ).unwrap();
        }
        let action = RuleAction {
            uid: 7,
            forwards: vec!["to@example.test".into()],
            ..Default::default()
        };
        assert!(
            forward_rule_mail(&engine, "acc", "INBOX", &action, 3)
                .await
                .unwrap()
        );
        let db = engine.db.lock().unwrap();
        assert!(!store::rule_forward_pending(&db, "acc", "INBOX", 7, 3).unwrap());
        let trash: bool = db
            .query_row("SELECT trash FROM rule_actions WHERE uid=7", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert!(trash);
    }

    // A forward's send outlives the sync that started it; a retry meanwhile
    // must wait for it, not send alongside.
    #[tokio::test]
    async fn a_forward_sends_one_at_a_time_and_its_slot_is_forgotten() {
        let engine = memory_engine();
        let first = RuleForwardSlot::acquire(&engine, "acc", "INBOX", 7, 3).await;
        let other = RuleForwardSlot::acquire(&engine, "acc", "INBOX", 8, 3).await;
        let waiting = tokio::spawn({
            let engine = engine.clone();
            async move { RuleForwardSlot::acquire(&engine, "acc", "INBOX", 7, 3).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            !waiting.is_finished(),
            "a second send of the forward went ahead"
        );
        drop(first);
        // Still wanted by the waiter, so a newcomer would queue behind it.
        let second = tokio::time::timeout(Duration::from_secs(5), waiting)
            .await
            .expect("the waiting send never got its turn")
            .unwrap();
        assert!(
            engine
                .rule_forwards
                .lock()
                .unwrap()
                .contains_key("acc\nINBOX\n7\n3")
        );
        drop(second);
        drop(other);
        assert!(engine.rule_forwards.lock().unwrap().is_empty());
    }

    // The host hears of a forward before it starts and once it is over, failed
    // or not.
    #[tokio::test]
    async fn a_forward_is_reported_before_and_after() {
        let engine = memory_engine();
        let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = heard.clone();
        let _ = engine.rule_forwarding.set(Arc::new(move |active| {
            let log = log.clone();
            Box::pin(async move { log.lock().unwrap().push(active.to_string()) })
        }));
        let result: anyhow::Result<()> = report_forwarding(&engine, async {
            heard.lock().unwrap().push("sent".into());
            anyhow::bail!("refused")
        })
        .await;
        assert!(result.is_err());
        assert_eq!(*heard.lock().unwrap(), ["true", "sent", "false"]);
    }

    // A retry whose sync runs out while it waits for the slot leaves nothing
    // behind.
    #[tokio::test]
    async fn a_wait_for_a_forward_cut_short_forgets_its_slot() {
        let engine = memory_engine();
        let held = RuleForwardSlot::acquire(&engine, "acc", "INBOX", 7, 3).await;
        let cut = tokio::time::timeout(
            Duration::from_millis(20),
            RuleForwardSlot::acquire(&engine, "acc", "INBOX", 7, 3),
        )
        .await;
        assert!(cut.is_err(), "the slot was taken twice");
        drop(held);
        assert!(engine.rule_forwards.lock().unwrap().is_empty());
    }

    #[test]
    fn mail_bound_for_different_places_fails_separately() {
        let action = |uid, target: &str| RuleAction {
            uid,
            target: target.into(),
            ..RuleAction::default()
        };
        let batches = rule_action_batches(vec![
            action(1, "Gone"),
            action(2, "Work"),
            action(3, "Gone"),
        ]);
        let uids: Vec<Vec<u32>> = batches
            .iter()
            .map(|batch| batch.iter().map(|action| action.uid).collect())
            .collect();
        assert_eq!(uids, [vec![1, 3], vec![2]]);
    }

    #[test]
    fn moves_come_after_what_other_runs_want_done_to_the_same_mail() {
        let batches = rule_action_batches(vec![
            RuleAction {
                uid: 1,
                target: "Archive".into(),
                run: 1,
                ..RuleAction::default()
            },
            RuleAction {
                uid: 1,
                trash: true,
                mark_read: true,
                star: true,
                run: 2,
                ..RuleAction::default()
            },
            RuleAction {
                uid: 1,
                star: true,
                run: 3,
                ..RuleAction::default()
            },
        ]);
        assert_eq!(batches[0][0].run, 3);
        assert_eq!(batches.len(), 3);

        let order = in_queue_order(batches);
        assert_eq!(
            order.iter().map(|batch| batch[0].run).collect::<Vec<_>>(),
            [1, 2, 3]
        );
    }

    #[test]
    fn scheduled_and_manual_moves_keep_their_queue_order() {
        let batches = [0, -20, 10, -5]
            .into_iter()
            .map(|run| {
                vec![RuleAction {
                    run,
                    ..Default::default()
                }]
            })
            .collect();
        assert_eq!(
            in_queue_order(batches)
                .iter()
                .map(|b| b[0].run)
                .collect::<Vec<_>>(),
            [0, -5, 10, -20]
        );
    }

    #[test]
    fn a_message_to_copy_takes_a_turn_of_its_own() {
        let plain = |uid| RuleAction {
            uid,
            ..RuleAction::default()
        };
        let copying = |uid| RuleAction {
            uid,
            copies: vec![RuleCopy::default()],
            ..RuleAction::default()
        };
        let uids = |actions: Vec<RuleAction>| {
            one_turn(actions)
                .iter()
                .map(|it| it.uid)
                .collect::<Vec<_>>()
        };
        assert_eq!(uids(vec![copying(1), copying(2)]), [1]);
        assert_eq!(uids(vec![plain(1), plain(2), copying(3)]), [1, 2]);
        assert_eq!(uids((1..40).map(plain).collect()).len(), RULE_RUN_TURN);
        // Other runs' work on the message stays with it.
        assert_eq!(uids(vec![copying(1), plain(1), plain(2)]), [1, 1]);
    }

    #[test]
    fn a_move_waits_for_failed_work_on_the_same_message() {
        let action = |uid, target: &str| RuleAction {
            uid,
            target: target.into(),
            ..RuleAction::default()
        };
        let unfinished = BTreeSet::from([1]);
        let ready = ready_actions(
            vec![action(1, "Archive"), action(2, "Archive")],
            &unfinished,
        );
        assert_eq!(ready.iter().map(|it| it.uid).collect::<Vec<_>>(), [2]);
        assert_eq!(ready_actions(vec![action(1, "")], &unfinished).len(), 1);
    }

    #[test]
    fn mail_copied_to_different_places_fails_separately() {
        let action = |uid, folder: &str| RuleAction {
            uid,
            copies: vec![RuleCopy {
                account: "b".into(),
                folder: folder.into(),
                ..RuleCopy::default()
            }],
            ..RuleAction::default()
        };
        let batches = rule_action_batches(vec![action(1, "Gone"), action(2, "Work")]);
        assert_eq!(batches.len(), 2);
    }
}
