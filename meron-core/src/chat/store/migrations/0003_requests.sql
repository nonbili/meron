-- Whether somebody this account doesn't know began it, and the user hasn't said
-- yet whether they want to hear from them.
ALTER TABLE conversations ADD COLUMN requested INTEGER NOT NULL DEFAULT 0;
