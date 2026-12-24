//! What windows show and isn't here yet: they ask by looking, and are told once
//! it is.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::Instant;

/// When to try again, the first time and at the latest. In between it takes
/// longer each time.
const AGAIN: Duration = Duration::from_secs(5);
const AGAIN_AT_MOST: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Want {
    /// Of a person or conversation, by what the service calls it.
    Picture(String),
    /// What a link in a message leads to.
    Preview { message: i64, url: String },
}

#[derive(Default)]
struct Waiting {
    /// Where it is shown.
    chats: BTreeSet<i64>,
    tries: u32,
}

#[derive(Default)]
struct State {
    queue: VecDeque<Want>,
    /// Those that failed, and when to try again.
    later: Vec<(Instant, Want)>,
    /// All in either, and those being fetched.
    waiting: HashMap<Want, Waiting>,
}

#[derive(Default)]
pub struct Wants {
    state: Mutex<State>,
    added: Notify,
}

impl Wants {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|err| err.into_inner())
    }

    /// `soon` puts it before what is only listed.
    pub(super) fn add(&self, want: Want, chat: i64, soon: bool) {
        let mut state = self.state();
        let known = state.waiting.contains_key(&want);
        let waiting = state.waiting.entry(want.clone()).or_default();
        waiting.chats.insert(chat);
        if known {
            return;
        }
        match soon {
            true => state.queue.push_front(want),
            false => state.queue.push_back(want),
        }
        drop(state);
        self.added.notify_one();
    }

    /// Whoever was fetching is gone: begin again with all that is left.
    pub fn restart(&self) {
        let mut state = self.state();
        state.later.clear();
        state.queue = state.waiting.keys().cloned().collect();
    }

    /// What to fetch next, once there is something.
    pub async fn next(&self) -> Want {
        loop {
            let next = {
                let mut state = self.state();
                let now = Instant::now();
                let due = state.later.iter().position(|(at, _)| *at <= now);
                if let Some(due) = due {
                    return state.later.swap_remove(due).1;
                }
                if let Some(want) = state.queue.pop_front() {
                    return want;
                }
                state.later.iter().map(|(at, _)| *at).min()
            };
            match next {
                Some(at) => {
                    let _ = tokio::time::timeout_at(at, self.added.notified()).await;
                }
                None => self.added.notified().await,
            }
        }
    }

    /// It was looked for. Returns the chats that show it.
    pub fn finish(&self, want: &Want) -> Vec<i64> {
        let waiting = self.state().waiting.remove(want).unwrap_or_default();
        waiting.chats.into_iter().collect()
    }

    pub fn failed(&self, want: Want) {
        let mut state = self.state();
        let Some(waiting) = state.waiting.get_mut(&want) else {
            return;
        };
        let wait = AGAIN * 6u32.pow(waiting.tries.min(3));
        waiting.tries += 1;
        let at = Instant::now() + wait.min(AGAIN_AT_MOST);
        state.later.push((at, want));
        drop(state);
        self.added.notify_one();
    }
}
