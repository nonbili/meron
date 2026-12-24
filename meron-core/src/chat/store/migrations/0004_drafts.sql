-- What was written and not sent yet, in a chat or, by its name, one of its
-- threads.
CREATE TABLE drafts (
  conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  thread          TEXT NOT NULL DEFAULT '',
  text            TEXT NOT NULL,
  mentions        TEXT NOT NULL DEFAULT '[]',  -- JSON: whom the names in the text mean
  reply_to        INTEGER REFERENCES messages(id) ON DELETE SET NULL,
  PRIMARY KEY (conversation_id, thread)
) WITHOUT ROWID;
CREATE INDEX drafts_reply_idx ON drafts(reply_to) WHERE reply_to IS NOT NULL;
