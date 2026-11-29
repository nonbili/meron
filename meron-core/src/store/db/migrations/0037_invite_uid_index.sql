-- Invitation mail by the UID of the event it carries: a synced calendar's
-- event finds the invitation it answers, on a device that did not answer it.
CREATE INDEX IF NOT EXISTS messages_invite_uid_idx
  ON messages(json_extract(json, '$.invite.uid'))
  WHERE json_extract(json, '$.invite.uid') IS NOT NULL;
