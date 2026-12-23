//! One result list across accounts.

use anyhow::Result;
use serde::Serialize;
use std::sync::Arc;

use super::store::{ChatStore, SearchRow};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SearchHit {
    pub account: String,
    #[serde(flatten)]
    pub row: SearchRow,
}

/// The last hit of a page; the next page starts after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchCursor {
    pub date: i64,
    pub account: String,
    pub message_id: i64,
}

impl SearchHit {
    pub fn cursor(&self) -> SearchCursor {
        SearchCursor {
            date: self.row.date,
            account: self.account.clone(),
            message_id: self.row.message_id,
        }
    }
}

/// Search every account at once, newest first. Each account finds its own page
/// and the newest of them all make the result, so none can hide another's hits.
/// Hits of the same date go by account, then by message.
pub async fn search(
    accounts: &[(String, Arc<ChatStore>)],
    query: &str,
    after: Option<&SearchCursor>,
    limit: u32,
) -> Result<Vec<SearchHit>> {
    let tasks: Vec<_> = accounts
        .iter()
        .map(|(account, store)| {
            let (account, store, query) = (account.clone(), store.clone(), query.to_string());
            // On the cursor's date, accounts before its own are done and
            // those after it haven't started.
            let before = after.map(|cursor| match account.cmp(&cursor.account) {
                std::cmp::Ordering::Less => (cursor.date, i64::MIN),
                std::cmp::Ordering::Equal => (cursor.date, cursor.message_id),
                std::cmp::Ordering::Greater => (cursor.date, i64::MAX),
            });
            tokio::task::spawn_blocking(move || {
                let rows = store.search(&query, before, limit)?;
                anyhow::Ok(rows.into_iter().map(move |row| SearchHit {
                    account: account.clone(),
                    row,
                }))
            })
        })
        .collect();
    let mut hits = Vec::new();
    for task in tasks {
        hits.extend(task.await??);
    }
    hits.sort_by(|a, b| {
        (b.row.date.cmp(&a.row.date))
            .then_with(|| a.account.cmp(&b.account))
            .then_with(|| b.row.message_id.cmp(&a.row.message_id))
    });
    hits.truncate(limit as usize);
    Ok(hits)
}
