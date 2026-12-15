-- Thread cards and readers find a thread's rows by its card key: the thread
-- key, or `uid:<uid>` for a message without one. Nothing indexed that
-- expression, so each lookup read every message of the folder or account,
-- which grew with the mailbox (a page of cards in a 200,000-message inbox took
-- a quarter of a second). The expression must stay character-identical to the
-- one the queries in `store::threads` use, or SQLite won't match them to it.
-- Queries that also filter by folder write it `+folder`: without planner
-- statistics SQLite would rather walk `messages_list_idx` for the whole folder.

CREATE INDEX IF NOT EXISTS messages_card_key_idx
  ON messages(account, COALESCE(NULLIF(thread_key, ''), 'uid:' || uid));
