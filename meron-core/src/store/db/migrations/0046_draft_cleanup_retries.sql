-- How often discarding a scheduled message's draft has failed: on a multi-user
-- server, tries grow apart and come to an end.
ALTER TABLE scheduled_draft_cleanup ADD COLUMN retry_count INTEGER NOT NULL DEFAULT 0;
