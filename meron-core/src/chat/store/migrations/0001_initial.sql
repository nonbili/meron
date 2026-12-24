-- A chat account's database. One file per account, so nothing here names the
-- account. The tables are the same for every service: what only one service
-- understands lives in `adapter_state`.
CREATE TABLE meta (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

-- How far the service's updates are stored. Written in the transaction that
-- stores them, so the two can't disagree after a crash. `generation` counts
-- runtimes: a batch from an earlier one is refused. `last_id` was given to a
-- message or an outbox entry last. SQLite would give the id of a removed newest
-- row out again, and a late answer or click that still means the old row would
-- then be about another one.
CREATE TABLE sync_state (
  id         INTEGER PRIMARY KEY CHECK (id = 1),
  generation INTEGER NOT NULL DEFAULT 0,
  checkpoint BLOB,
  last_id    INTEGER NOT NULL DEFAULT 0
);
INSERT INTO sync_state (id) VALUES (1);

-- The adapter's own data: login keys, access hashes, device state.
CREATE TABLE adapter_state (
  space TEXT NOT NULL,
  key   TEXT NOT NULL,
  value BLOB NOT NULL,
  PRIMARY KEY (space, key)
) WITHOUT ROWID;

CREATE TABLE conversations (
  id           INTEGER PRIMARY KEY,
  remote_id    TEXT NOT NULL UNIQUE,
  kind         TEXT NOT NULL DEFAULT 'direct',  -- 'direct' | 'group' | 'channel'
  title        TEXT NOT NULL DEFAULT '',
  unread       INTEGER NOT NULL DEFAULT 0,
  muted_until  INTEGER NOT NULL DEFAULT 0,      -- ms; i64::MAX = forever
  pinned       INTEGER NOT NULL DEFAULT 0,
  archived     INTEGER NOT NULL DEFAULT 0,
  joined       INTEGER NOT NULL DEFAULT 1,
  -- Whether this account left it from here: it isn't shown until the account is
  -- in it again.
  hidden       INTEGER NOT NULL DEFAULT 0,
  -- Who invited this account while it isn't in it; '' = nobody.
  invited_by   TEXT NOT NULL DEFAULT '',
  -- Whether only messages that mention this account are to be announced.
  mentions_only INTEGER NOT NULL DEFAULT 0,
  capabilities TEXT NOT NULL DEFAULT '{}',
  last_date    INTEGER NOT NULL DEFAULT 0       -- newest message, for the chat list
);
CREATE INDEX conversations_list_idx ON conversations(archived, pinned DESC, last_date DESC, id DESC);

-- Spaces, workspaces, servers and folders. A conversation can be in several.
CREATE TABLE containers (
  id        INTEGER PRIMARY KEY,
  remote_id TEXT NOT NULL UNIQUE,
  kind      TEXT NOT NULL DEFAULT 'folder',
  title     TEXT NOT NULL DEFAULT ''
);
CREATE TABLE container_members (
  container_id    INTEGER NOT NULL REFERENCES containers(id) ON DELETE CASCADE,
  conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  sort            INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (container_id, conversation_id)
) WITHOUT ROWID;
CREATE INDEX container_members_conversation_idx ON container_members(conversation_id);

CREATE TABLE actors (
  id           INTEGER PRIMARY KEY,
  remote_id    TEXT NOT NULL UNIQUE,
  name         TEXT NOT NULL DEFAULT '',
  username     TEXT NOT NULL DEFAULT '',
  is_self      INTEGER NOT NULL DEFAULT 0,
  is_bot       INTEGER NOT NULL DEFAULT 0,
  capabilities TEXT                      -- of a direct conversation with them, for when there is one
);

-- `synced` is 0 while only the answer to a send says where the message is: what
-- came just before it may not have been received then.
CREATE TABLE messages (
  id              INTEGER PRIMARY KEY,   -- ours, stable for the message's life; the FTS docid
  conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  sender_id       INTEGER REFERENCES actors(id),
  outgoing        INTEGER NOT NULL DEFAULT 0,
  mentions_me     INTEGER NOT NULL DEFAULT 0,
  position        INTEGER NOT NULL,      -- the adapter's order within the conversation
  synced          INTEGER NOT NULL DEFAULT 1,
  date            INTEGER NOT NULL,      -- ms: sent when the service says, else received
  thread          TEXT NOT NULL DEFAULT '',
  reply_scope     TEXT,                  -- the message answered, which may not be stored
  reply_ref       TEXT,
  revision        INTEGER NOT NULL DEFAULT 0,  -- grows with each edit
  edited          INTEGER NOT NULL DEFAULT 0,
  state           TEXT NOT NULL DEFAULT 'ok',  -- 'ok' | 'undecryptable' | 'pending' | 'failed' | 'uncertain'
  text            TEXT NOT NULL DEFAULT '',
  content         TEXT NOT NULL DEFAULT '{}',  -- JSON: entities, media, notices
  expires_at      INTEGER,               -- ms; gone after this
  expires_after   INTEGER                -- ms from when this account reads it
);
CREATE INDEX messages_timeline_idx ON messages(conversation_id, position, id);
CREATE INDEX messages_mentions_idx ON messages(conversation_id, position) WHERE mentions_me = 1;
CREATE INDEX messages_thread_idx ON messages(conversation_id, thread, position, id)
  WHERE thread <> '';
CREATE INDEX messages_date_idx ON messages(date, id);
CREATE INDEX messages_expiry_idx ON messages(expires_at) WHERE expires_at IS NOT NULL;

-- What services call a message. A message can have several names (XMPP) or
-- none (IRC). `scope` is where a name is unique: everywhere for Matrix, one
-- channel or all private chats for Telegram.
CREATE TABLE message_refs (
  scope      TEXT NOT NULL,
  ref        TEXT NOT NULL,
  message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  PRIMARY KEY (scope, ref)
) WITHOUT ROWID;
CREATE INDEX message_refs_message_idx ON message_refs(message_id);

-- Messages deleted on the service, so history fetched later doesn't bring
-- them back.
CREATE TABLE tombstones (
  scope TEXT NOT NULL,
  ref   TEXT NOT NULL,
  PRIMARY KEY (scope, ref)
) WITHOUT ROWID;

-- Edits and reactions that arrived before their message.
CREATE TABLE early_changes (
  id     INTEGER PRIMARY KEY,
  scope  TEXT NOT NULL,
  ref    TEXT NOT NULL,
  change TEXT NOT NULL
);
CREATE INDEX early_changes_ref_idx ON early_changes(scope, ref);

CREATE TABLE reactions (
  message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  actor_id   INTEGER NOT NULL REFERENCES actors(id) ON DELETE CASCADE,
  key        TEXT NOT NULL,
  PRIMARY KEY (message_id, actor_id, key)
) WITHOUT ROWID;
-- For services that send counts rather than each person's reaction.
CREATE TABLE reaction_totals (
  message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  key        TEXT NOT NULL,
  count      INTEGER NOT NULL,
  mine       INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (message_id, key)
) WITHOUT ROWID;

CREATE TABLE read_markers (
  conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  reader          TEXT NOT NULL,         -- actor remote id; '' = this account
  position        INTEGER NOT NULL,
  PRIMARY KEY (conversation_id, reader)
) WITHOUT ROWID;

-- History known to be missing: the positions strictly between the bounds.
CREATE TABLE gaps (
  conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  after           INTEGER NOT NULL,      -- i64::MIN = from the start
  before          INTEGER NOT NULL,      -- i64::MAX = to the newest
  PRIMARY KEY (conversation_id, after, before)
) WITHOUT ROWID;

-- Work the adapter owes, such as refetching a channel that fell too far
-- behind. Recorded in the transaction that skips ahead.
CREATE TABLE recovery_jobs (
  key        TEXT PRIMARY KEY,
  payload    BLOB NOT NULL,
  attempts   INTEGER NOT NULL DEFAULT 0,
  not_before INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;

-- What the user asked for and the service hasn't confirmed.
CREATE TABLE outbox (
  id              INTEGER PRIMARY KEY,
  txn             TEXT NOT NULL UNIQUE,
  conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  message_id      INTEGER REFERENCES messages(id) ON DELETE CASCADE,  -- the local copy of a send
  command         TEXT NOT NULL,
  prepared        BLOB,                  -- the identity it is sent with, fixed before the first try
  delivery        TEXT,                  -- 'deduplicated' | 'reconcilable' | 'best_effort'
  state           TEXT NOT NULL DEFAULT 'queued',  -- 'queued' | 'sending' | 'accepted' | 'uncertain' | 'failed'
  attempts        INTEGER NOT NULL DEFAULT 0,
  not_before      INTEGER NOT NULL DEFAULT 0,
  error           TEXT NOT NULL DEFAULT ''
);
CREATE INDEX outbox_state_idx ON outbox(state, id);
CREATE INDEX outbox_message_idx ON outbox(message_id);

-- Where the files of a message were uploaded to, and the keys to them, are kept
-- only until it is known how sending it ended.
CREATE TRIGGER outbox_uploads_deleted AFTER DELETE ON outbox BEGIN
  DELETE FROM adapter_state WHERE space = 'uploaded' AND key = OLD.txn;
END;
CREATE TRIGGER outbox_uploads_renewed AFTER UPDATE OF txn ON outbox BEGIN
  DELETE FROM adapter_state WHERE space = 'uploaded' AND key = OLD.txn;
END;

-- Substring search, as for mail (see the store's first migration).
CREATE VIRTUAL TABLE messages_fts USING fts5(
  text, content='messages', content_rowid='id', tokenize='trigram'
);
CREATE TRIGGER messages_ai AFTER INSERT ON messages BEGIN
  INSERT INTO messages_fts(rowid, text) VALUES (new.id, new.text);
END;
CREATE TRIGGER messages_ad AFTER DELETE ON messages BEGIN
  INSERT INTO messages_fts(messages_fts, rowid, text) VALUES ('delete', old.id, old.text);
END;
CREATE TRIGGER messages_au AFTER UPDATE OF text ON messages BEGIN
  INSERT INTO messages_fts(messages_fts, rowid, text) VALUES ('delete', old.id, old.text);
  INSERT INTO messages_fts(rowid, text) VALUES (new.id, new.text);
END;
