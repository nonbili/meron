-- Whether a message came through a mailing list: a list of people asks this
-- of all mail, and `json` holds whole HTML bodies.
CREATE INDEX IF NOT EXISTS messages_mailing_list_idx
  ON messages(account, json_extract(json, '$.mailing_list'))
  WHERE json_extract(json, '$.mailing_list') IS NOT NULL;
