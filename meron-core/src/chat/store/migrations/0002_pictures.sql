-- What people and conversations look like, by what the service calls them: one
-- with a person, or a channel that writes, has one name for both.
CREATE TABLE pictures (
  name        TEXT PRIMARY KEY,
  source      TEXT,                       -- the adapter's name for the picture; '' = has none; NULL = not known
  asked       INTEGER NOT NULL DEFAULT 0, -- ms: when the service was asked for `source`; 0 = it said so by itself
  file        TEXT NOT NULL DEFAULT '',   -- the one that is here
  file_source TEXT NOT NULL DEFAULT ''    -- and its `source`
) WITHOUT ROWID;

-- Finds a message by somebody: some people can only be asked about that way.
CREATE INDEX messages_sender_idx ON messages(sender_id, id);
