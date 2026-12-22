-- Mailboxes synced before the `$Forwarded` keyword was looked for read every
-- message's keywords once more (see `store::tags::needs_tag_baseline`).
ALTER TABLE folder_state ADD COLUMN reread_keywords INTEGER NOT NULL DEFAULT 0;
UPDATE folder_state SET reread_keywords = 1;
