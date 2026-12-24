//! Keeps one account going: syncing, owed recovery work, the outbox, and
//! messages that disappear.
//!
//! They run side by side and fail alone. When syncing fails, for any
//! reason, the adapter starts over from the last committed checkpoint, so an
//! error never leaves it running with state the store doesn't have.

use anyhow::Result;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio::task::JoinSet;

use super::adapter::{
    Action, ChatAdapter, Delivery, Member, Outcome, Prepared, Sink, VerifyInput, VerifyStep,
};
use super::store::{ChatEvent, ChatStore, OutboxEntry};
use crate::log::Level;

/// A connection that held this long was a good one: the next failure starts
/// from the shortest wait again.
const STABLE_AFTER: Duration = Duration::from_secs(60);
/// A connection that held this long is up.
const SETTLED_AFTER: Duration = Duration::from_secs(5);
/// How often to ask what became of a send before leaving it to the user.
const RECONCILE_TRIES: i64 = 5;
/// How late a message may disappear.
const EXPIRE_EVERY: Duration = Duration::from_secs(5);

pub struct AccountRuntime {
    sink: Sink,
    adapter: Arc<dyn ChatAdapter>,
    problem: Problem,
    signed_out: Arc<AtomicBool>,
    tasks: JoinSet<()>,
}

/// Why the account isn't syncing, or empty.
type Problem = Arc<Mutex<String>>;

impl AccountRuntime {
    /// Start syncing a signed-in account. A runtime still going for the same
    /// store can no longer commit.
    pub async fn start(store: Arc<ChatStore>, adapter: Arc<dyn ChatAdapter>) -> Result<Self> {
        let generation = on_store(&store, |store| store.begin_run()).await?;
        let sink = Sink {
            store: store.clone(),
            generation,
        };
        let mut tasks = JoinSet::new();
        let problem = Problem::default();
        let signed_out = Arc::new(AtomicBool::new(false));
        tasks.spawn(sync(
            adapter.clone(),
            sink.clone(),
            problem.clone(),
            signed_out.clone(),
        ));
        tasks.spawn(recover(adapter.clone(), sink.clone()));
        tasks.spawn(send(adapter.clone(), store.clone()));
        tasks.spawn(expire(store));
        Ok(Self {
            sink,
            adapter,
            problem,
            signed_out,
            tasks,
        })
    }

    /// Why the account isn't syncing, or empty while nothing says it isn't.
    pub fn problem(&self) -> String {
        lock(&self.problem).clone()
    }

    /// Whether the service has ended the account's session.
    pub fn is_signed_out(&self) -> bool {
        self.signed_out.load(Ordering::Relaxed)
    }

    /// Fetch about `limit` messages older than `before`, or the newest ones,
    /// into the store. For the gap the user is looking at.
    pub async fn load_history(
        &self,
        conversation: &str,
        before: Option<i64>,
        limit: u32,
    ) -> Result<()> {
        self.adapter
            .load_history(conversation, before, limit, self.sink.clone())
            .await
    }

    pub async fn load_thread(&self, conversation: &str, thread: &str) -> Result<()> {
        self.adapter
            .load_thread(conversation, thread, self.sink.clone())
            .await
    }

    pub async fn act(&self, action: Action) -> Result<Option<String>> {
        self.adapter.act(action, self.sink.clone()).await
    }

    pub async fn typing(&self, conversation: &str, active: bool) -> Result<()> {
        self.adapter.typing(conversation, active).await
    }

    pub async fn members(
        &self,
        conversation: &str,
        typed: &str,
        many: bool,
    ) -> Result<(Vec<Member>, bool)> {
        let sink = self.sink.clone();
        self.adapter.members(conversation, typed, many, sink).await
    }

    pub async fn verify(&self, input: VerifyInput) -> Result<VerifyStep> {
        self.adapter.verify(input, self.sink.clone()).await
    }

    /// Stop, and wait until nothing of this run can write to the store.
    /// A send cut short is picked up by the next start.
    pub async fn stop(mut self) -> Result<()> {
        self.tasks.shutdown().await;
        // A commit already handed to the database finishes first, then this
        // ends the run.
        on_store(&self.sink.store, |store| store.begin_run()).await?;
        Ok(())
    }
}

/// Remove messages as their time runs out. An account that can't be started
/// needs it as well.
pub(super) async fn expire(store: Arc<ChatStore>) {
    loop {
        if let Err(err) = on_store(&store, |store| store.remove_expired(now_ms())).await {
            crate::mlog!(Level::Warn, "chat", "removing expired messages: {err:#}");
        }
        tokio::time::sleep(EXPIRE_EVERY).await;
    }
}

/// Run a database call off the async threads.
async fn on_store<T: Send + 'static>(
    store: &Arc<ChatStore>,
    call: impl FnOnce(&ChatStore) -> Result<T> + Send + 'static,
) -> Result<T> {
    let store = store.clone();
    tokio::task::spawn_blocking(move || call(&store)).await?
}

fn warn(adapter: &dyn ChatAdapter, what: &str, err: &anyhow::Error) {
    crate::mlog!(
        Level::Warn,
        "chat",
        "{}: {what}: {err:#}",
        adapter.service()
    );
}

/// 1 s, doubling up to about 4 min.
fn backoff(attempts: i64) -> Duration {
    Duration::from_secs(1 << attempts.clamp(0, 8))
}

fn lock(problem: &Problem) -> std::sync::MutexGuard<'_, String> {
    problem.lock().unwrap_or_else(|err| err.into_inner())
}

/// Record a problem, or that it is over, and have windows look again.
fn report(problem: &Problem, store: &ChatStore, now: String) {
    let changed = std::mem::replace(&mut *lock(problem), now.clone()) != now;
    if changed {
        store.notify(ChatEvent::Status);
    }
}

async fn sync(
    adapter: Arc<dyn ChatAdapter>,
    sink: Sink,
    problem: Problem,
    signed_out: Arc<AtomicBool>,
) {
    let mut failures = 0;
    loop {
        let started = Instant::now();
        let run = async {
            let checkpoint = on_store(&sink.store, |store| store.checkpoint()).await?;
            adapter.run(checkpoint, sink.clone()).await
        };
        tokio::pin!(run);
        let result = tokio::select! {
            result = &mut run => result,
            () = tokio::time::sleep(SETTLED_AFTER) => {
                signed_out.store(false, Ordering::Relaxed);
                report(&problem, &sink.store, String::new());
                run.await
            }
        };
        if let Err(err) = result {
            warn(&*adapter, "syncing stopped", &err);
            signed_out.store(adapter.is_signed_out(&err), Ordering::Relaxed);
            report(&problem, &sink.store, format!("{err:#}"));
        }
        if started.elapsed() >= STABLE_AFTER {
            failures = 0;
        }
        tokio::time::sleep(backoff(failures)).await;
        failures += 1;
    }
}

async fn recover(adapter: Arc<dyn ChatAdapter>, sink: Sink) {
    let wake = sink.store.jobs_changed.clone();
    repeat(
        &sink.store.clone(),
        &wake,
        ChatStore::next_job_at,
        || async {
            let Some(job) = on_store(&sink.store, |store| store.next_job(now_ms())).await? else {
                return Ok(false);
            };
            let key = job.key.clone();
            if let Err(err) = adapter.recover(job, sink.clone()).await {
                warn(&*adapter, "recovery failed", &err);
            }
            // A finished job is gone by now. Any other must not come straight back.
            on_store(&sink.store, move |store| store.delay_job(&key, now_ms())).await?;
            Ok(true)
        },
    )
    .await;
}

/// Sends go one at a time: the order the user sent them in is worth more than
/// speed.
async fn send(adapter: Arc<dyn ChatAdapter>, store: Arc<ChatStore>) {
    let mut attempt = 0;
    let interrupted = loop {
        match on_store(&store, |store| store.interrupted_sends()).await {
            Ok(entries) => break entries,
            Err(err) => warn(&*adapter, "can't read interrupted sends", &err),
        }
        tokio::time::sleep(backoff(attempt)).await;
        attempt += 1;
    };
    for entry in interrupted {
        if let Some(prepared) = entry.prepared.clone() {
            finish(&*adapter, &store, &entry, &prepared, Outcome::Uncertain).await;
        }
    }
    let wake = store.sends_changed.clone();
    repeat(&store, &wake, ChatStore::next_send_at, || async {
        let Some(entry) = on_store(&store, |store| store.next_send(now_ms())).await? else {
            return Ok(false);
        };
        let prepared = match entry.prepared.clone() {
            Some(prepared) => prepared,
            None => match adapter.prepare(&entry.txn, entry.command.clone()) {
                Ok(prepared) => prepared,
                Err(err) => {
                    let outcome = Outcome::Rejected(format!("{err:#}"));
                    settle(&*adapter, &store, entry.id, outcome).await;
                    return Ok(true);
                }
            },
        };
        {
            let (id, prepared) = (entry.id, prepared.clone());
            on_store(&store, move |store| store.mark_sending(id, &prepared)).await?;
        }
        let outcome = match adapter.execute(&prepared).await {
            Ok(outcome) => outcome,
            Err(err) => {
                warn(&*adapter, "sending failed", &err);
                Outcome::Uncertain
            }
        };
        finish(&*adapter, &store, &entry, &prepared, outcome).await;
        Ok(true)
    })
    .await;
}

/// Record how a try ended. What "uncertain" leads to depends on what the
/// service promises.
async fn finish(
    adapter: &dyn ChatAdapter,
    store: &Arc<ChatStore>,
    entry: &OutboxEntry,
    prepared: &Prepared,
    mut outcome: Outcome,
) {
    if outcome == Outcome::Uncertain {
        match prepared.delivery {
            Delivery::Deduplicated => {
                outcome = Outcome::RetryAfter(backoff(entry.attempts).as_millis() as i64);
            }
            Delivery::Reconcilable => {
                for attempt in 0..RECONCILE_TRIES {
                    match adapter.reconcile(prepared).await {
                        Ok(found) => {
                            outcome = found;
                            break;
                        }
                        Err(err) => warn(adapter, "can't check on a send", &err),
                    }
                    tokio::time::sleep(backoff(attempt)).await;
                }
            }
            Delivery::BestEffort => {}
        }
    }
    settle(adapter, store, entry.id, outcome).await;
}

/// Store how a send ended, for as long as that takes. Going on without it, as
/// on a full disk, would leave the entry marked as on its way, and all behind
/// it waiting.
async fn settle(adapter: &dyn ChatAdapter, store: &Arc<ChatStore>, entry: i64, outcome: Outcome) {
    for attempt in 0.. {
        let outcome = outcome.clone();
        let stored = on_store(store, move |store| {
            store.finish_send(entry, &outcome, now_ms())
        });
        match stored.await {
            Ok(()) => return,
            Err(err) => warn(adapter, "can't store how a send ended", &err),
        }
        tokio::time::sleep(backoff(attempt)).await;
    }
}

/// Call `step` until it finds nothing to do, then wait for `wake` or the next
/// due time.
async fn repeat<F: Future<Output = Result<bool>>>(
    store: &Arc<ChatStore>,
    wake: &Notify,
    next_due_at: fn(&ChatStore) -> Result<Option<i64>>,
    mut step: impl FnMut() -> F,
) {
    loop {
        match step().await {
            Ok(true) => continue,
            Ok(false) => {}
            Err(err) => {
                crate::mlog!(Level::Warn, "chat", "chat database: {err:#}");
                tokio::time::sleep(backoff(3)).await;
                continue;
            }
        }
        let due = on_store(store, next_due_at).await;
        // Something may be due and still wait for an earlier send.
        let wait = due
            .ok()
            .flatten()
            .map_or(60_000, |at| at.saturating_sub(now_ms()).clamp(250, 60_000));
        let _ = tokio::time::timeout(Duration::from_millis(wait as u64), wake.notified()).await;
    }
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}
