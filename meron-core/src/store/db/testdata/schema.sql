PRAGMA user_version = 39;

-- table account_secrets
CREATE TABLE account_secrets (
  account_id TEXT PRIMARY KEY,
  blob       TEXT NOT NULL
);

-- table accounts
CREATE TABLE accounts (
  id           TEXT PRIMARY KEY,
  engine       TEXT NOT NULL DEFAULT 'mail',     -- 'mail' | 'rss'
  provider     TEXT NOT NULL DEFAULT 'custom',   -- 'custom' | 'gmail' | 'rss'
  email        TEXT NOT NULL DEFAULT '',
  display_name TEXT NOT NULL DEFAULT '',
  avatar_url   TEXT NOT NULL DEFAULT '',
  sender_name TEXT NOT NULL DEFAULT '',         -- sender name
  config       TEXT NOT NULL DEFAULT '{}',       -- JSON connection metadata (mail)
  prefs        TEXT NOT NULL DEFAULT '{}',       -- user preferences (see AccountPrefs)
  sort_order   INTEGER NOT NULL DEFAULT 0,
  created_at   INTEGER NOT NULL DEFAULT 0,
  updated_at   INTEGER NOT NULL DEFAULT 0
);

-- table active_message_syncs
CREATE TABLE active_message_syncs (
           id    INTEGER PRIMARY KEY AUTOINCREMENT,
           epoch INTEGER NOT NULL,
           owner TEXT NOT NULL
         );

-- table carddav_accounts
CREATE TABLE carddav_accounts (
                id TEXT PRIMARY KEY, server TEXT NOT NULL, username TEXT NOT NULL,
                google INTEGER NOT NULL DEFAULT 0, UNIQUE(server, username)
            );

-- table carddav_books
CREATE TABLE carddav_books (
                id TEXT PRIMARY KEY, account TEXT NOT NULL REFERENCES carddav_accounts(id) ON DELETE CASCADE,
                url TEXT NOT NULL, name TEXT NOT NULL, enabled INTEGER NOT NULL DEFAULT 1,
                sync_token TEXT NOT NULL DEFAULT '', UNIQUE(account, url)
            );

-- table carddav_cards
CREATE TABLE carddav_cards (
                book TEXT NOT NULL REFERENCES carddav_books(id) ON DELETE CASCADE,
                url TEXT NOT NULL, etag TEXT NOT NULL, name TEXT NOT NULL, emails TEXT NOT NULL,
                invalid INTEGER NOT NULL DEFAULT 0, note TEXT NOT NULL DEFAULT '', PRIMARY KEY(book, url)
            );

-- table contact_participants
CREATE TABLE contact_participants (
           message_id INTEGER NOT NULL,
           account    TEXT NOT NULL,
           folder     TEXT NOT NULL,
           addr_key   TEXT NOT NULL,
           name       TEXT NOT NULL,
           addr       TEXT NOT NULL,
           date       INTEGER NOT NULL,
           PRIMARY KEY (message_id, addr_key, name)
         ) WITHOUT ROWID;

-- table contacts
CREATE TABLE contacts (
           account   TEXT NOT NULL,
           folder    TEXT NOT NULL,
           addr_key  TEXT NOT NULL,
           name      TEXT NOT NULL,
           addr      TEXT NOT NULL,
           count     INTEGER NOT NULL,
           last_date INTEGER NOT NULL,
           PRIMARY KEY (account, folder, addr_key, name)
         ) WITHOUT ROWID;

-- table dav_accounts
CREATE TABLE dav_accounts (
  id           TEXT PRIMARY KEY,
  server_url   TEXT NOT NULL DEFAULT '',  -- as the user typed it
  username     TEXT NOT NULL DEFAULT '',
  display_name TEXT NOT NULL DEFAULT '',
  home         TEXT NOT NULL DEFAULT '',  -- calendar-home-set, found by discovery
  last_sync_at INTEGER NOT NULL DEFAULT 0,
  last_error   TEXT NOT NULL DEFAULT '',
  json         TEXT NOT NULL DEFAULT '{}',
  created_at   INTEGER NOT NULL DEFAULT 0,
  updated_at   INTEGER NOT NULL DEFAULT 0
);

-- table dav_calendars
CREATE TABLE dav_calendars (
  id         TEXT PRIMARY KEY,
  account    TEXT NOT NULL,
  url        TEXT NOT NULL,
  name       TEXT NOT NULL DEFAULT '',
  color      TEXT NOT NULL DEFAULT '',
  components TEXT NOT NULL DEFAULT '',     -- comma-separated: VEVENT,VTODO; empty = any
  ctag       TEXT NOT NULL DEFAULT '',     -- as of the last completed sync
  sync_token TEXT NOT NULL DEFAULT '',
  read_only  INTEGER NOT NULL DEFAULT 0,
  enabled    INTEGER NOT NULL DEFAULT 1,
  sort_order INTEGER NOT NULL DEFAULT 0,
  json       TEXT NOT NULL DEFAULT '{}',
  created_at INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL DEFAULT 0,
  UNIQUE (account, url)
);

-- table dav_objects
CREATE TABLE dav_objects (
  calendar TEXT NOT NULL,
  url      TEXT NOT NULL,
  etag     TEXT NOT NULL DEFAULT '',     -- empty: fetch again on the next sync
  local_id TEXT NOT NULL DEFAULT '',     -- events.id; empty for what is not shown (a VTODO)
  state    TEXT NOT NULL DEFAULT '',     -- '' in step | created | changed | deleted
  moved_to TEXT NOT NULL DEFAULT '',     -- a deletion that waits for this URL's create
  PRIMARY KEY (calendar, url)
);

-- table events
CREATE TABLE events (
           id          TEXT PRIMARY KEY,
           title       TEXT NOT NULL DEFAULT '',
           notes       TEXT NOT NULL DEFAULT '',
           location    TEXT NOT NULL DEFAULT '',
           start_at    INTEGER NOT NULL DEFAULT 0,   -- all-day: UTC midnight
           end_at      INTEGER NOT NULL DEFAULT 0,   -- exclusive
           all_day     INTEGER NOT NULL DEFAULT 0,
           recurring   INTEGER NOT NULL DEFAULT 0,
           rrule       TEXT NOT NULL DEFAULT '',     -- daily | weekly | monthly | yearly
           tzid        TEXT NOT NULL DEFAULT '',     -- the zone a repeat keeps its time in
           account     TEXT NOT NULL DEFAULT '',     -- mail link; empty for an event made here
           thread_id   TEXT NOT NULL DEFAULT '',
           message_id  TEXT NOT NULL DEFAULT '',
           invite_uid  TEXT NOT NULL DEFAULT '',     -- iCalendar UID of an accepted invitation
           recurrence_id INTEGER NOT NULL DEFAULT 0, -- an invitation to one occurrence alone; 0 = the event
           response    TEXT NOT NULL DEFAULT '',     -- accepted | tentative
           ics         TEXT NOT NULL DEFAULT '',
           json        TEXT NOT NULL DEFAULT '{}',
           created_at  INTEGER NOT NULL DEFAULT 0,
           updated_at  INTEGER NOT NULL DEFAULT 0
         , alerts TEXT, calendar TEXT NOT NULL DEFAULT '');

-- table folder_state
CREATE TABLE folder_state (
  account        TEXT NOT NULL,
  folder         TEXT NOT NULL,
  uidvalidity    INTEGER,
  uid_next       INTEGER,
  highest_modseq INTEGER,
  PRIMARY KEY (account, folder)
);

-- table folders
CREATE TABLE folders (
  account   TEXT NOT NULL,
  name      TEXT NOT NULL,
  delimiter TEXT, special_use TEXT, notify INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (account, name)
);

-- table google_grants
CREATE TABLE google_grants (
                email TEXT PRIMARY KEY, id TEXT NOT NULL UNIQUE, scopes TEXT NOT NULL DEFAULT ''
            );

-- table google_task_accounts
CREATE TABLE google_task_accounts (
    email TEXT PRIMARY KEY,
    last_error TEXT NOT NULL DEFAULT '',
    last_sync_at INTEGER NOT NULL DEFAULT 0
);

-- table google_task_items
CREATE TABLE google_task_items (
    id TEXT PRIMARY KEY,
    list_id TEXT NOT NULL REFERENCES google_task_lists(id) ON DELETE CASCADE,
    remote_id TEXT,
    etag TEXT NOT NULL DEFAULT '',
    state TEXT NOT NULL DEFAULT '',
    UNIQUE(list_id, remote_id)
);

-- table google_task_lists
CREATE TABLE google_task_lists (
    id TEXT PRIMARY KEY,
    email TEXT NOT NULL REFERENCES google_task_accounts(email) ON DELETE CASCADE,
    remote_id TEXT NOT NULL,
    UNIQUE(email, remote_id)
);

-- table invite_responses
CREATE TABLE invite_responses (
           account       TEXT NOT NULL,
           uid           TEXT NOT NULL,     -- iCalendar UID
           recurrence_id INTEGER NOT NULL DEFAULT 0,   -- 0 = the whole series
           response      TEXT NOT NULL,     -- accepted | tentative | declined
           sequence      INTEGER NOT NULL DEFAULT 0,
           responded_at  INTEGER NOT NULL DEFAULT 0, this_and_future INTEGER NOT NULL DEFAULT 0,
           PRIMARY KEY (account, uid, recurrence_id)
         );

-- table local_contacts
CREATE TABLE local_contacts (
    id TEXT PRIMARY KEY,
    version TEXT NOT NULL,
    vcard TEXT NOT NULL,
    name TEXT NOT NULL,
    emails TEXT NOT NULL,
    note TEXT NOT NULL DEFAULT ''
);

-- table mail_search_hits
CREATE TABLE mail_search_hits (
  token      TEXT NOT NULL,
  account    TEXT NOT NULL,
  query      TEXT NOT NULL,
  scope      TEXT NOT NULL,
  position   INTEGER NOT NULL,
  folder     TEXT NOT NULL,
  uid        INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (token, position)
);

-- table mail_search_pending
CREATE TABLE mail_search_pending (
  token   TEXT NOT NULL,
  account TEXT NOT NULL,
  folder  TEXT NOT NULL,
  uid     INTEGER NOT NULL,
  date    INTEGER NOT NULL,
  PRIMARY KEY (token, folder, uid)
);

-- table mail_search_snapshots
CREATE TABLE mail_search_snapshots (
  token        TEXT PRIMARY KEY,
  account      TEXT NOT NULL,
  query        TEXT NOT NULL,
  scope        TEXT NOT NULL,
  cache_resume TEXT,
  created_at   INTEGER NOT NULL
);

-- table message_tags
CREATE TABLE message_tags (
            account    TEXT NOT NULL,
            tag_key    TEXT NOT NULL,
            tag        TEXT NOT NULL,
            state      INTEGER NOT NULL DEFAULT 0,
            updated_at INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (account, tag_key, tag)
         ) WITHOUT ROWID;

-- table messages
CREATE TABLE messages (
  id               INTEGER PRIMARY KEY,   -- stable surrogate rowid; survives VACUUM, is the FTS docid
  account          TEXT NOT NULL,
  folder           TEXT NOT NULL,   -- mail: IMAP folder; rss: subscription id
  msg_id           TEXT NOT NULL,   -- mail: uid as string; rss: item key
  uid              INTEGER NOT NULL DEFAULT 0,   -- mail uid; 0 for rss
  subject          TEXT,
  from_name        TEXT,
  from_addr        TEXT,
  date             INTEGER NOT NULL DEFAULT 0,   -- send time, epoch seconds (0 = unknown)
  seen             INTEGER NOT NULL DEFAULT 0,
  starred          INTEGER NOT NULL DEFAULT 0,
  thread_key       TEXT,
  body             TEXT,
  json             TEXT NOT NULL DEFAULT '{}', recipients TEXT, files TEXT, server_tags TEXT,   -- JSON catch-all (recipients, body_html, rss fields)
  UNIQUE (account, folder, msg_id)   -- real message identity (mail UID / rss item key)
);

-- table messages_fts
CREATE VIRTUAL TABLE messages_fts USING fts5(
  subject, from_name, from_addr, body,
  content='messages', content_rowid='id',
  tokenize='trigram'
);

-- table messages_recipients_fts
CREATE VIRTUAL TABLE messages_recipients_fts USING fts5(
  recipients,
  content='messages', content_rowid='id',
  tokenize='trigram'
);

-- table meta
CREATE TABLE meta (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

-- table observed_mail_identities
CREATE TABLE observed_mail_identities (
  account       TEXT NOT NULL,
  identity      TEXT NOT NULL,
  first_seen_at INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (account, identity)
);

-- table openpgp_accounts
CREATE TABLE openpgp_accounts (
  account_id TEXT PRIMARY KEY,
  enabled    INTEGER NOT NULL DEFAULT 0
);

-- table openpgp_key_used
CREATE TABLE openpgp_key_used (
  addr        TEXT PRIMARY KEY,
  fingerprint TEXT NOT NULL,
  used_at     INTEGER NOT NULL
);

-- table openpgp_offer_dismissed
CREATE TABLE openpgp_offer_dismissed (
  account_id TEXT NOT NULL,
  addr       TEXT NOT NULL,
  PRIMARY KEY (account_id, addr)
);

-- table openpgp_own_keys
CREATE TABLE openpgp_own_keys (
  fingerprint TEXT PRIMARY KEY,
  account_id  TEXT NOT NULL,
  secret_key  BLOB NOT NULL,
  is_default  INTEGER NOT NULL DEFAULT 1,
  added_at    INTEGER NOT NULL
);

-- table openpgp_peer_keys
CREATE TABLE openpgp_peer_keys (
  addr        TEXT NOT NULL,
  fingerprint TEXT NOT NULL,
  public_key  BLOB NOT NULL,
  source      TEXT NOT NULL,
  verified    INTEGER NOT NULL DEFAULT 0,
  first_seen  INTEGER NOT NULL,
  last_seen   INTEGER NOT NULL,
  PRIMARY KEY (addr, fingerprint)
);

-- table openpgp_sign_plain
CREATE TABLE openpgp_sign_plain (
  account_id TEXT PRIMARY KEY
);

-- table pending_secret_writes
CREATE TABLE pending_secret_writes (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            kind TEXT NOT NULL,
            row_key TEXT NOT NULL,
            sealed_value BLOB
        );

-- table reminder_deliveries
CREATE TABLE reminder_deliveries (
            key TEXT PRIMARY KEY,
            delivered_at INTEGER NOT NULL
         );

-- table removed_message_uids
CREATE TABLE removed_message_uids (
           account TEXT NOT NULL,
           folder  TEXT NOT NULL,
           uid     INTEGER NOT NULL,
           epoch   INTEGER NOT NULL,
           PRIMARY KEY (account, folder, uid)
         ) WITHOUT ROWID;

-- table rule_actions
CREATE TABLE rule_actions (
            account     TEXT NOT NULL,
            folder      TEXT NOT NULL,
            uid         INTEGER NOT NULL,
            uidvalidity INTEGER NOT NULL,
            mark_read   INTEGER NOT NULL DEFAULT 0,
            star        INTEGER NOT NULL DEFAULT 0,
            trash       INTEGER NOT NULL DEFAULT 0,
            target      TEXT NOT NULL DEFAULT '',
            copies      TEXT NOT NULL DEFAULT '[]',
            rule_ids    TEXT NOT NULL DEFAULT '[]',
            run         INTEGER NOT NULL DEFAULT 0,
            attempts    INTEGER NOT NULL DEFAULT 0, forwards TEXT NOT NULL DEFAULT '[]',
            PRIMARY KEY (account, folder, uid, run)
         ) WITHOUT ROWID;

-- table rule_activation
CREATE TABLE rule_activation (rule_id TEXT PRIMARY KEY, event_sequence INTEGER NOT NULL) WITHOUT ROWID;

-- table rule_evaluations
CREATE TABLE rule_evaluations (
            message INTEGER NOT NULL,
            rule_id TEXT NOT NULL,
            event_sequence INTEGER NOT NULL,
            query TEXT NOT NULL,
            PRIMARY KEY (message, rule_id)
         ) WITHOUT ROWID;

-- table rule_event_sequence
CREATE TABLE rule_event_sequence (id INTEGER PRIMARY KEY CHECK (id = 1), value INTEGER NOT NULL);

-- table rule_events
CREATE TABLE rule_events (
            message INTEGER PRIMARY KEY,
            arrived_at INTEGER,
            read_at INTEGER
         , arrived_sequence INTEGER NOT NULL DEFAULT 1, read_sequence INTEGER NOT NULL DEFAULT 1);

-- table rule_firings
CREATE TABLE rule_firings (
            message INTEGER NOT NULL,
            rule_id TEXT NOT NULL,
            PRIMARY KEY (message, rule_id)
         ) WITHOUT ROWID;

-- table rule_log
CREATE TABLE rule_log (
            id      INTEGER PRIMARY KEY AUTOINCREMENT,
            at      INTEGER NOT NULL,
            rule_id TEXT NOT NULL,
            account TEXT NOT NULL,
            subject TEXT NOT NULL DEFAULT '',
            count   INTEGER NOT NULL DEFAULT 1,
            failed  INTEGER NOT NULL DEFAULT 0,
            detail  TEXT NOT NULL DEFAULT ''
         );

-- table settings
CREATE TABLE settings (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

-- table subscriptions
CREATE TABLE subscriptions (
  id            TEXT PRIMARY KEY,
  account       TEXT NOT NULL,
  url           TEXT NOT NULL UNIQUE,
  title         TEXT NOT NULL DEFAULT '',
  site_url      TEXT NOT NULL DEFAULT '',
  feed_title    TEXT NOT NULL DEFAULT '',
  enabled       INTEGER NOT NULL DEFAULT 1,
  last_sync_at  INTEGER NOT NULL DEFAULT 0,
  last_error    TEXT NOT NULL DEFAULT '',
  etag          TEXT NOT NULL DEFAULT '',
  last_modified TEXT NOT NULL DEFAULT '',
  created_at    INTEGER NOT NULL DEFAULT 0,
  updated_at    INTEGER NOT NULL DEFAULT 0
, json TEXT NOT NULL DEFAULT '{}');

-- table sync_changes
CREATE TABLE sync_changes (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            source TEXT NOT NULL,
            row_key TEXT NOT NULL,
            deleted INTEGER NOT NULL CHECK (deleted IN (0, 1))
        );

-- table sync_devices
CREATE TABLE sync_devices (
            id TEXT PRIMARY KEY NOT NULL,
            name TEXT NOT NULL DEFAULT '',
            platform TEXT NOT NULL DEFAULT '',
            last_segment INTEGER NOT NULL DEFAULT 0
        );

-- table sync_received_accounts
CREATE TABLE sync_received_accounts (
            account TEXT PRIMARY KEY NOT NULL
        ) WITHOUT ROWID;

-- table sync_records
CREATE TABLE sync_records (
            kind TEXT NOT NULL,
            id TEXT NOT NULL,
            account TEXT,
            wall_ms INTEGER NOT NULL,
            counter INTEGER NOT NULL,
            device_id TEXT NOT NULL,
            deleted INTEGER NOT NULL CHECK (deleted IN (0, 1)),
            payload BLOB,
            PRIMARY KEY (kind, id),
            CHECK (deleted = 0 OR payload IS NULL)
        ) WITHOUT ROWID;

-- table sync_state
CREATE TABLE sync_state (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            applying INTEGER NOT NULL DEFAULT 0 CHECK (applying IN (0, 1))
        );

-- table task_lists
CREATE TABLE task_lists (
  id         TEXT PRIMARY KEY,
  title      TEXT NOT NULL DEFAULT '',
  sort_order INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL DEFAULT 0
);

-- table tasks
CREATE TABLE tasks (
  id           TEXT PRIMARY KEY,
  list_id      TEXT NOT NULL,
  title        TEXT NOT NULL DEFAULT '',
  notes        TEXT NOT NULL DEFAULT '',
  due_at       INTEGER NOT NULL DEFAULT 0,   -- 0 = no due date
  completed_at INTEGER NOT NULL DEFAULT 0,   -- 0 = not done
  sort_order   INTEGER NOT NULL DEFAULT 0,
  account      TEXT NOT NULL DEFAULT '',     -- mail link; empty for a plain task
  thread_id    TEXT NOT NULL DEFAULT '',
  message_id   TEXT NOT NULL DEFAULT '',
  json         TEXT NOT NULL DEFAULT '{}',
  created_at   INTEGER NOT NULL DEFAULT 0,
  updated_at   INTEGER NOT NULL DEFAULT 0
);

-- table uncached_unseen
CREATE TABLE uncached_unseen (
           account TEXT NOT NULL,
           folder  TEXT NOT NULL,
           uid     INTEGER NOT NULL,
           PRIMARY KEY (account, folder, uid)
         ) WITHOUT ROWID;

-- index contact_participants_date_idx
CREATE INDEX contact_participants_date_idx
           ON contact_participants(account, folder, addr_key, name, date DESC);

-- index dav_objects_local_idx
CREATE INDEX dav_objects_local_idx ON dav_objects(local_id) WHERE local_id <> '';

-- index events_calendar_idx
CREATE INDEX events_calendar_idx ON events(calendar) WHERE calendar <> '';

-- index events_invite_idx
CREATE UNIQUE INDEX events_invite_idx
           ON events(account, invite_uid, recurrence_id) WHERE invite_uid <> '';

-- index events_start_idx
CREATE INDEX events_start_idx ON events(start_at);

-- index mail_search_hits_created_idx
CREATE INDEX mail_search_hits_created_idx
  ON mail_search_hits(account, created_at);

-- index mail_search_pending_account_idx
CREATE INDEX mail_search_pending_account_idx
  ON mail_search_pending(account);

-- index mail_search_pending_order_idx
CREATE INDEX mail_search_pending_order_idx
  ON mail_search_pending(token, date DESC, uid DESC, folder DESC);

-- index mail_search_snapshots_created_idx
CREATE INDEX mail_search_snapshots_created_idx
  ON mail_search_snapshots(account, created_at);

-- index message_tags_tag_idx
CREATE INDEX message_tags_tag_idx ON message_tags(account, tag);

-- index messages_date_idx
CREATE INDEX messages_date_idx    ON messages(account, folder, date, uid);

-- index messages_invite_uid_idx
CREATE INDEX messages_invite_uid_idx
  ON messages(json_extract(json, '$.invite.uid'))
  WHERE json_extract(json, '$.invite.uid') IS NOT NULL;

-- index messages_list_idx
CREATE INDEX messages_list_idx    ON messages(account, folder, uid);

-- index messages_message_id_idx
CREATE INDEX messages_message_id_idx
  ON messages(account, lower(COALESCE(json_extract(json, '$.message_id'), '')));

-- index messages_starred_all_idx
CREATE INDEX messages_starred_all_idx ON messages(date, uid) WHERE starred <> 0;

-- index messages_starred_idx
CREATE INDEX messages_starred_idx ON messages(account, folder, date, uid) WHERE starred <> 0;

-- index messages_tag_key_idx
CREATE INDEX messages_tag_key_idx ON messages(account, COALESCE(NULLIF(lower(trim(COALESCE(json_extract(json, '$.message_id'), ''), ' <>')), ''), 'uid:' || folder || ':' || uid)) WHERE uid <> 0;

-- index messages_thread_key_idx
CREATE INDEX messages_thread_key_idx
  ON messages(account, lower(COALESCE(thread_key, '')));

-- index messages_unread_idx
CREATE INDEX messages_unread_idx  ON messages(account, folder, date, uid) WHERE seen = 0;

-- index openpgp_own_keys_account
CREATE INDEX openpgp_own_keys_account ON openpgp_own_keys(account_id);

-- index subscriptions_account_idx
CREATE INDEX subscriptions_account_idx ON subscriptions(account);

-- index tasks_list_idx
CREATE INDEX tasks_list_idx ON tasks(list_id, sort_order);

-- index tasks_thread_idx
CREATE INDEX tasks_thread_idx ON tasks(thread_id);

-- trigger contact_participants_ad
CREATE TRIGGER contact_participants_ad AFTER DELETE ON contact_participants BEGIN
           DELETE FROM contacts
             WHERE account = old.account AND folder = old.folder
               AND addr_key = old.addr_key AND name = old.name AND count = 1;
           UPDATE contacts SET count = count - 1,
             last_date = CASE WHEN last_date = old.date THEN (
               SELECT date FROM contact_participants
               WHERE account = old.account AND folder = old.folder
                 AND addr_key = old.addr_key AND name = old.name
               ORDER BY date DESC LIMIT 1
             ) ELSE last_date END
             WHERE account = old.account AND folder = old.folder
               AND addr_key = old.addr_key AND name = old.name;
         END;

-- trigger contact_participants_ai
CREATE TRIGGER contact_participants_ai AFTER INSERT ON contact_participants BEGIN
           INSERT INTO contacts(account, folder, addr_key, name, addr, count, last_date)
           VALUES(new.account, new.folder, new.addr_key, new.name, new.addr, 1, new.date)
           ON CONFLICT(account, folder, addr_key, name) DO UPDATE SET
             count = count + 1, addr = max(addr, excluded.addr),
             last_date = max(last_date, excluded.last_date);
         END;

-- trigger contacts_ad
CREATE TRIGGER contacts_ad AFTER DELETE ON messages BEGIN
           DELETE FROM contact_participants WHERE message_id = old.id;
         END;

-- trigger contacts_ai
CREATE TRIGGER contacts_ai AFTER INSERT ON messages BEGIN
           INSERT INTO contact_participants(message_id, account, folder, addr_key, name, addr, date)
           SELECT new.id, new.account, new.folder, lower(trim(addr)), trim(COALESCE(name, '')),
                  max(trim(addr)), new.date
           FROM (SELECT new.from_name AS name, new.from_addr AS addr
         UNION ALL SELECT json_extract(value, '$.name'), json_extract(value, '$.addr')
               FROM json_each(new.json, '$.to') WHERE type = 'object' UNION ALL SELECT json_extract(value, '$.name'), json_extract(value, '$.addr')
               FROM json_each(new.json, '$.cc') WHERE type = 'object') WHERE new.uid <> 0 AND trim(COALESCE(addr, '')) <> ''
           GROUP BY lower(trim(addr)), trim(COALESCE(name, ''));
         END;

-- trigger contacts_au
CREATE TRIGGER contacts_au
           AFTER UPDATE OF id, account, folder, uid, from_name, from_addr, json, date ON messages
           WHEN old.id IS NOT new.id OR old.account IS NOT new.account
             OR old.folder IS NOT new.folder OR (old.uid <> 0) IS NOT (new.uid <> 0)
             OR old.from_name IS NOT new.from_name OR old.from_addr IS NOT new.from_addr
             OR json_extract(old.json, '$.to', '$.cc') IS NOT json_extract(new.json, '$.to', '$.cc')
             OR old.date IS NOT new.date
         BEGIN
           DELETE FROM contact_participants WHERE message_id = old.id;
           INSERT INTO contact_participants(message_id, account, folder, addr_key, name, addr, date)
           SELECT new.id, new.account, new.folder, lower(trim(addr)), trim(COALESCE(name, '')),
                  max(trim(addr)), new.date
           FROM (SELECT new.from_name AS name, new.from_addr AS addr
         UNION ALL SELECT json_extract(value, '$.name'), json_extract(value, '$.addr')
               FROM json_each(new.json, '$.to') WHERE type = 'object' UNION ALL SELECT json_extract(value, '$.name'), json_extract(value, '$.addr')
               FROM json_each(new.json, '$.cc') WHERE type = 'object') WHERE new.uid <> 0 AND trim(COALESCE(addr, '')) <> ''
           GROUP BY lower(trim(addr)), trim(COALESCE(name, ''));
         END;

-- trigger messages_ad
CREATE TRIGGER messages_ad AFTER DELETE ON messages BEGIN
  INSERT INTO messages_fts(messages_fts, rowid, subject, from_name, from_addr, body)
  VALUES ('delete', old.id, old.subject, old.from_name, old.from_addr, old.body);
END;

-- trigger messages_ai
CREATE TRIGGER messages_ai AFTER INSERT ON messages BEGIN
  INSERT INTO messages_fts(rowid, subject, from_name, from_addr, body)
  VALUES (new.id, new.subject, new.from_name, new.from_addr, new.body);
END;

-- trigger messages_au
CREATE TRIGGER messages_au AFTER UPDATE OF subject, from_name, from_addr, body ON messages
         WHEN old.subject IS NOT new.subject OR old.from_name IS NOT new.from_name
           OR old.from_addr IS NOT new.from_addr OR old.body IS NOT new.body
         BEGIN
           INSERT INTO messages_fts(messages_fts, rowid, subject, from_name, from_addr, body)
           VALUES ('delete', old.id, old.subject, old.from_name, old.from_addr, old.body);
           INSERT INTO messages_fts(rowid, subject, from_name, from_addr, body)
           VALUES (new.id, new.subject, new.from_name, new.from_addr, new.body);
         END;

-- trigger messages_recipients_ad
CREATE TRIGGER messages_recipients_ad AFTER DELETE ON messages BEGIN
  INSERT INTO messages_recipients_fts(messages_recipients_fts, rowid, recipients)
  VALUES ('delete', old.id, old.recipients);
END;

-- trigger messages_recipients_ai
CREATE TRIGGER messages_recipients_ai AFTER INSERT ON messages BEGIN
  INSERT INTO messages_recipients_fts(rowid, recipients) VALUES (new.id, new.recipients);
END;

-- trigger messages_recipients_au
CREATE TRIGGER messages_recipients_au AFTER UPDATE OF recipients ON messages
         WHEN old.recipients IS NOT new.recipients
         BEGIN
           INSERT INTO messages_recipients_fts(messages_recipients_fts, rowid, recipients)
           VALUES ('delete', old.id, old.recipients);
           INSERT INTO messages_recipients_fts(rowid, recipients) VALUES (new.id, new.recipients);
         END;

-- trigger messages_uncached_unseen_ai
CREATE TRIGGER messages_uncached_unseen_ai AFTER INSERT ON messages
         WHEN new.uid <> 0 BEGIN
           DELETE FROM uncached_unseen
            WHERE account = new.account AND folder = new.folder AND uid = new.uid;
         END;

-- trigger messages_uncached_unseen_au
CREATE TRIGGER messages_uncached_unseen_au
         AFTER UPDATE OF account, folder, uid ON messages
         WHEN new.uid <> 0 BEGIN
           DELETE FROM uncached_unseen
            WHERE account = new.account AND folder = new.folder AND uid = new.uid;
         END;

-- trigger observe_mail_identity_ai
CREATE TRIGGER observe_mail_identity_ai AFTER INSERT ON messages WHEN new.uid <> 0 BEGIN
             INSERT INTO observed_mail_identities(account, identity, first_seen_at)
             VALUES(new.account, CASE
               WHEN json_extract(new.json, '$.gmail_msg_id') IS NOT NULL THEN 'gmail:' || json_extract(new.json, '$.gmail_msg_id')
               WHEN COALESCE(json_extract(new.json, '$.message_id'), '') <> '' THEN 'message-id:' || lower(json_extract(new.json, '$.message_id'))
               ELSE 'uid:' || lower(new.folder) || ':' || new.uid END, unixepoch())
             ON CONFLICT DO NOTHING;
             END;

-- trigger observe_mail_identity_au
CREATE TRIGGER observe_mail_identity_au AFTER UPDATE OF json, uid, folder, account ON messages WHEN new.uid <> 0 AND (old.json IS NOT new.json OR old.uid IS NOT new.uid OR old.folder IS NOT new.folder OR old.account IS NOT new.account) BEGIN
             INSERT INTO observed_mail_identities(account, identity, first_seen_at)
             VALUES(new.account, CASE
               WHEN json_extract(new.json, '$.gmail_msg_id') IS NOT NULL THEN 'gmail:' || json_extract(new.json, '$.gmail_msg_id')
               WHEN COALESCE(json_extract(new.json, '$.message_id'), '') <> '' THEN 'message-id:' || lower(json_extract(new.json, '$.message_id'))
               ELSE 'uid:' || lower(new.folder) || ':' || new.uid END, unixepoch())
             ON CONFLICT DO NOTHING;
             END;

-- trigger rule_arrival_au
CREATE TRIGGER rule_arrival_au AFTER UPDATE OF arrived_at ON rule_events
         WHEN old.arrived_at IS NULL AND new.arrived_at IS NOT NULL BEGIN
            UPDATE rule_event_sequence SET value = value + 1;
            UPDATE rule_events SET arrived_sequence = (SELECT value FROM rule_event_sequence) WHERE message = new.message;
         END;

-- trigger rule_evaluations_au
CREATE TRIGGER rule_evaluations_au AFTER UPDATE OF subject, from_name, from_addr, date, json, files, recipients, seen, starred ON messages
         WHEN new.subject IS NOT old.subject OR new.from_name IS NOT old.from_name
           OR new.from_addr IS NOT old.from_addr OR new.date IS NOT old.date
           OR new.json IS NOT old.json OR new.files IS NOT old.files
           OR new.recipients IS NOT old.recipients OR new.seen IS NOT old.seen
           OR new.starred IS NOT old.starred BEGIN
            DELETE FROM rule_evaluations WHERE message = new.id;
         END;

-- trigger rule_events_ad
CREATE TRIGGER rule_events_ad AFTER DELETE ON messages BEGIN
            DELETE FROM rule_events WHERE message = old.id;
            DELETE FROM rule_firings WHERE message = old.id;
            DELETE FROM rule_evaluations WHERE message = old.id;
         END;

-- trigger rule_events_ai
CREATE TRIGGER rule_events_ai AFTER INSERT ON messages WHEN new.uid <> 0 BEGIN
            INSERT INTO rule_events (message) VALUES (new.id);
         END;

-- trigger rule_events_au
CREATE TRIGGER rule_events_au AFTER UPDATE OF seen ON messages
         WHEN new.uid <> 0 AND old.seen <> new.seen BEGIN
            UPDATE rule_event_sequence SET value = value + 1 WHERE new.seen <> 0;
            UPDATE rule_events SET
                read_at = CASE WHEN new.seen <> 0 THEN unixepoch() ELSE NULL END,
                read_sequence = (SELECT value FROM rule_event_sequence)
            WHERE message = new.id;
         END;

-- trigger rule_tag_evaluations_ad
CREATE TRIGGER rule_tag_evaluations_ad AFTER DELETE ON message_tags BEGIN
            DELETE FROM rule_evaluations WHERE message IN
                (SELECT id FROM messages WHERE uid <> 0 AND account = old.account AND COALESCE(NULLIF(lower(trim(COALESCE(json_extract(json, '$.message_id'), ''), ' <>')), ''), 'uid:' || folder || ':' || uid) = old.tag_key);
         END;

-- trigger rule_tag_evaluations_ai
CREATE TRIGGER rule_tag_evaluations_ai AFTER INSERT ON message_tags BEGIN
            DELETE FROM rule_evaluations WHERE message IN
                (SELECT id FROM messages WHERE uid <> 0 AND account = new.account AND COALESCE(NULLIF(lower(trim(COALESCE(json_extract(json, '$.message_id'), ''), ' <>')), ''), 'uid:' || folder || ':' || uid) = new.tag_key);
         END;

-- trigger rule_tag_evaluations_au
CREATE TRIGGER rule_tag_evaluations_au AFTER UPDATE ON message_tags
         WHEN new.state IS NOT old.state OR new.tag IS NOT old.tag
           OR new.account IS NOT old.account OR new.tag_key IS NOT old.tag_key BEGIN
            DELETE FROM rule_evaluations WHERE message IN
                (SELECT id FROM messages WHERE uid <> 0 AND account = old.account AND COALESCE(NULLIF(lower(trim(COALESCE(json_extract(json, '$.message_id'), ''), ' <>')), ''), 'uid:' || folder || ':' || uid) = old.tag_key
                 UNION SELECT id FROM messages WHERE uid <> 0 AND account = new.account AND COALESCE(NULLIF(lower(trim(COALESCE(json_extract(json, '$.message_id'), ''), ' <>')), ''), 'uid:' || folder || ':' || uid) = new.tag_key);
         END;

-- trigger sync_account_secrets_delete
CREATE TRIGGER sync_account_secrets_delete AFTER DELETE ON account_secrets
             WHEN (SELECT applying FROM sync_state) = 0 AND (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.blob) THEN OLD.blob END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.blob) THEN OLD.blob END, '$.password') END, '') IS NOT NULL)) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local')))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('account_secrets', OLD.account_id, 1);
             END;

-- trigger sync_account_secrets_insert
CREATE TRIGGER sync_account_secrets_insert AFTER INSERT ON account_secrets
             WHEN (SELECT applying FROM sync_state) = 0 AND (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.blob) THEN NEW.blob END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.blob) THEN NEW.blob END, '$.password') END, '') IS NOT NULL)) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local')))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('account_secrets', NEW.account_id, 0);
             END;

-- trigger sync_account_secrets_update
CREATE TRIGGER sync_account_secrets_update AFTER UPDATE OF account_id, blob ON account_secrets
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 ((((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.blob) THEN OLD.blob END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.blob) THEN OLD.blob END, '$.password') END, '') IS NOT NULL)) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local'))) AND (NOT (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.blob) THEN NEW.blob END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.blob) THEN NEW.blob END, '$.password') END, '') IS NOT NULL)) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local'))) OR OLD.account_id IS NOT NEW.account_id))
                 OR ((((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.blob) THEN NEW.blob END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.blob) THEN NEW.blob END, '$.password') END, '') IS NOT NULL)) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local'))) AND (NOT (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.blob) THEN OLD.blob END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.blob) THEN OLD.blob END, '$.password') END, '') IS NOT NULL)) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local'))) OR OLD.account_id IS NOT NEW.account_id OR NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.blob) THEN OLD.blob END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.blob) THEN OLD.blob END, '$.password') END, '') IS NOT NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.blob) THEN NEW.blob END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.blob) THEN NEW.blob END, '$.password') END, '')))
             )
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'account_secrets', OLD.account_id, 1
                 WHERE (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.blob) THEN OLD.blob END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.blob) THEN OLD.blob END, '$.password') END, '') IS NOT NULL)) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local'))) AND (NOT (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.blob) THEN NEW.blob END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.blob) THEN NEW.blob END, '$.password') END, '') IS NOT NULL)) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local'))) OR OLD.account_id IS NOT NEW.account_id);
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'account_secrets', NEW.account_id, 0
                 WHERE (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.blob) THEN NEW.blob END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.blob) THEN NEW.blob END, '$.password') END, '') IS NOT NULL)) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local'))) AND (NOT (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.blob) THEN OLD.blob END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.blob) THEN OLD.blob END, '$.password') END, '') IS NOT NULL)) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local'))) OR OLD.account_id IS NOT NEW.account_id OR NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.blob) THEN OLD.blob END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.blob) THEN OLD.blob END, '$.password') END, '') IS NOT NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.blob) THEN NEW.blob END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.blob) THEN NEW.blob END, '$.password') END, ''));
             END;

-- trigger sync_accounts_delete
CREATE TRIGGER sync_accounts_delete AFTER DELETE ON accounts
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (OLD.engine IN ('mail', 'rss')))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('accounts', OLD.id, 1);
             END;

-- trigger sync_accounts_insert
CREATE TRIGGER sync_accounts_insert AFTER INSERT ON accounts
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (NEW.engine IN ('mail', 'rss')))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('accounts', NEW.id, 0);
             END;

-- trigger sync_accounts_prefs_delete
CREATE TRIGGER sync_accounts_prefs_delete AFTER DELETE ON accounts
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (OLD.engine IN ('mail', 'rss')))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('accounts.prefs', OLD.id, 1);
             END;

-- trigger sync_accounts_prefs_insert
CREATE TRIGGER sync_accounts_prefs_insert AFTER INSERT ON accounts
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (NEW.engine IN ('mail', 'rss')))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('accounts.prefs', NEW.id, 0);
             END;

-- trigger sync_accounts_prefs_update
CREATE TRIGGER sync_accounts_prefs_update AFTER UPDATE OF id, engine, prefs ON accounts
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 (((1) AND (OLD.engine IN ('mail', 'rss'))) AND (NOT ((1) AND (NEW.engine IN ('mail', 'rss'))) OR OLD.id IS NOT NEW.id))
                 OR (((1) AND (NEW.engine IN ('mail', 'rss'))) AND (NOT ((1) AND (OLD.engine IN ('mail', 'rss'))) OR OLD.id IS NOT NEW.id OR json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.load_remote_images') IS NOT json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.load_remote_images')
                     OR json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.included_in_unified') IS NOT json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.included_in_unified')
                     OR json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.paused') IS NOT json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.paused')
                     OR json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.conversation_html') IS NOT json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.conversation_html')
                     OR json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.save_sent_copy') IS NOT json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.save_sent_copy')
                     OR json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.rss_sync_interval_minutes') IS NOT json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.rss_sync_interval_minutes')
                     OR json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.aliases') IS NOT json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.aliases')
                     OR json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.signature') IS NOT json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.signature')
                     OR json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.color') IS NOT json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.color')
                     OR CASE WHEN json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.chat_wallpaper.kind') = 'preset' THEN json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.chat_wallpaper.presetId') END IS NOT CASE WHEN json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.chat_wallpaper.kind') = 'preset' THEN json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.chat_wallpaper.presetId') END))
             )
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'accounts.prefs', OLD.id, 1
                 WHERE ((1) AND (OLD.engine IN ('mail', 'rss'))) AND (NOT ((1) AND (NEW.engine IN ('mail', 'rss'))) OR OLD.id IS NOT NEW.id);
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'accounts.prefs', NEW.id, 0
                 WHERE ((1) AND (NEW.engine IN ('mail', 'rss'))) AND (NOT ((1) AND (OLD.engine IN ('mail', 'rss'))) OR OLD.id IS NOT NEW.id OR json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.load_remote_images') IS NOT json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.load_remote_images')
                     OR json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.included_in_unified') IS NOT json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.included_in_unified')
                     OR json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.paused') IS NOT json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.paused')
                     OR json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.conversation_html') IS NOT json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.conversation_html')
                     OR json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.save_sent_copy') IS NOT json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.save_sent_copy')
                     OR json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.rss_sync_interval_minutes') IS NOT json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.rss_sync_interval_minutes')
                     OR json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.aliases') IS NOT json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.aliases')
                     OR json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.signature') IS NOT json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.signature')
                     OR json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.color') IS NOT json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.color')
                     OR CASE WHEN json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.chat_wallpaper.kind') = 'preset' THEN json_extract(CASE WHEN json_valid(OLD.prefs) THEN OLD.prefs END, '$.chat_wallpaper.presetId') END IS NOT CASE WHEN json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.chat_wallpaper.kind') = 'preset' THEN json_extract(CASE WHEN json_valid(NEW.prefs) THEN NEW.prefs END, '$.chat_wallpaper.presetId') END);
             END;

-- trigger sync_accounts_proxy_password_delete
CREATE TRIGGER sync_accounts_proxy_password_delete AFTER DELETE ON accounts
             WHEN (SELECT applying FROM sync_state) = 0 AND (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.password') END, '') IS NOT NULL)) AND (OLD.engine IN ('mail', 'rss')))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('accounts.proxy_password', OLD.id, 1);
             END;

-- trigger sync_accounts_proxy_password_insert
CREATE TRIGGER sync_accounts_proxy_password_insert AFTER INSERT ON accounts
             WHEN (SELECT applying FROM sync_state) = 0 AND (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.password') END, '') IS NOT NULL)) AND (NEW.engine IN ('mail', 'rss')))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('accounts.proxy_password', NEW.id, 0);
             END;

-- trigger sync_accounts_proxy_password_update
CREATE TRIGGER sync_accounts_proxy_password_update AFTER UPDATE OF id, engine, config ON accounts
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 ((((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.password') END, '') IS NOT NULL)) AND (OLD.engine IN ('mail', 'rss'))) AND (NOT (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.password') END, '') IS NOT NULL)) AND (NEW.engine IN ('mail', 'rss'))) OR OLD.id IS NOT NEW.id))
                 OR ((((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.password') END, '') IS NOT NULL)) AND (NEW.engine IN ('mail', 'rss'))) AND (NOT (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.password') END, '') IS NOT NULL)) AND (OLD.engine IN ('mail', 'rss'))) OR OLD.id IS NOT NEW.id OR NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.password') END, '') IS NOT NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.password') END, '')))
             )
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'accounts.proxy_password', OLD.id, 1
                 WHERE (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.password') END, '') IS NOT NULL)) AND (OLD.engine IN ('mail', 'rss'))) AND (NOT (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.password') END, '') IS NOT NULL)) AND (NEW.engine IN ('mail', 'rss'))) OR OLD.id IS NOT NEW.id);
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'accounts.proxy_password', NEW.id, 0
                 WHERE (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.password') END, '') IS NOT NULL)) AND (NEW.engine IN ('mail', 'rss'))) AND (NOT (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.password') END, '') IS NOT NULL)) AND (OLD.engine IN ('mail', 'rss'))) OR OLD.id IS NOT NEW.id OR NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.password') END, '') IS NOT NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.password') END, ''));
             END;

-- trigger sync_accounts_update
CREATE TRIGGER sync_accounts_update AFTER UPDATE OF id, engine, provider, email, display_name, sender_name, sort_order, config ON accounts
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 (((1) AND (OLD.engine IN ('mail', 'rss'))) AND (NOT ((1) AND (NEW.engine IN ('mail', 'rss'))) OR OLD.id IS NOT NEW.id))
                 OR (((1) AND (NEW.engine IN ('mail', 'rss'))) AND (NOT ((1) AND (OLD.engine IN ('mail', 'rss'))) OR OLD.id IS NOT NEW.id OR OLD.engine IS NOT NEW.engine
                     OR OLD.provider IS NOT NEW.provider
                     OR OLD.email IS NOT NEW.email
                     OR OLD.display_name IS NOT NEW.display_name
                     OR OLD.sender_name IS NOT NEW.sender_name
                     OR OLD.sort_order IS NOT NEW.sort_order
                     OR json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.host') IS NOT json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.host')
                     OR json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.port') IS NOT json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.port')
                     OR json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.username') IS NOT json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.username')
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.host'), '') IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.host'), '')
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.port'), 993) IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.port'), 993)
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.user'), '') IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.user'), '')
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.tls'), 1) IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.tls'), 1)
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.starttls'), 0) IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.starttls'), 0)
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.smtp_host'), '') IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.smtp_host'), '')
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.smtp_port'), 587) IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.smtp_port'), 587)
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.smtp_tls'), 1) IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.smtp_tls'), 1)
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.smtp_starttls'), 0) IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.smtp_starttls'), 0)
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.auth_type'), 'password') IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.auth_type'), 'password')
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.oauth_client_id'), '') IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.oauth_client_id'), '')
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.oauth_token_url'), '') IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.oauth_token_url'), '')
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.oauth_scope'), '') IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.oauth_scope'), '')
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.mode'), 'global') IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.mode'), 'global')
                     OR NULLIF(lower(trim(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.cert_pin'))), '') IS NOT NULLIF(lower(trim(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.cert_pin'))), '')
                     OR NULLIF(lower(trim(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.smtp_cert_pin'))), '') IS NOT NULLIF(lower(trim(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.smtp_cert_pin'))), '')))
             )
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'accounts', OLD.id, 1
                 WHERE ((1) AND (OLD.engine IN ('mail', 'rss'))) AND (NOT ((1) AND (NEW.engine IN ('mail', 'rss'))) OR OLD.id IS NOT NEW.id);
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'accounts', NEW.id, 0
                 WHERE ((1) AND (NEW.engine IN ('mail', 'rss'))) AND (NOT ((1) AND (OLD.engine IN ('mail', 'rss'))) OR OLD.id IS NOT NEW.id OR OLD.engine IS NOT NEW.engine
                     OR OLD.provider IS NOT NEW.provider
                     OR OLD.email IS NOT NEW.email
                     OR OLD.display_name IS NOT NEW.display_name
                     OR OLD.sender_name IS NOT NEW.sender_name
                     OR OLD.sort_order IS NOT NEW.sort_order
                     OR json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.host') IS NOT json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.host')
                     OR json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.port') IS NOT json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.port')
                     OR json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.username') IS NOT json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.username')
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.host'), '') IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.host'), '')
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.port'), 993) IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.port'), 993)
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.user'), '') IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.user'), '')
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.tls'), 1) IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.tls'), 1)
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.starttls'), 0) IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.starttls'), 0)
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.smtp_host'), '') IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.smtp_host'), '')
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.smtp_port'), 587) IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.smtp_port'), 587)
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.smtp_tls'), 1) IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.smtp_tls'), 1)
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.smtp_starttls'), 0) IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.smtp_starttls'), 0)
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.auth_type'), 'password') IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.auth_type'), 'password')
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.oauth_client_id'), '') IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.oauth_client_id'), '')
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.oauth_token_url'), '') IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.oauth_token_url'), '')
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.oauth_scope'), '') IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.oauth_scope'), '')
                     OR COALESCE(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.proxy.mode'), 'global') IS NOT COALESCE(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.proxy.mode'), 'global')
                     OR NULLIF(lower(trim(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.cert_pin'))), '') IS NOT NULLIF(lower(trim(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.cert_pin'))), '')
                     OR NULLIF(lower(trim(json_extract(CASE WHEN json_valid(OLD.config) THEN OLD.config END, '$.smtp_cert_pin'))), '') IS NOT NULLIF(lower(trim(json_extract(CASE WHEN json_valid(NEW.config) THEN NEW.config END, '$.smtp_cert_pin'))), ''));
             END;

-- trigger sync_carddav_accounts_delete
CREATE TRIGGER sync_carddav_accounts_delete AFTER DELETE ON carddav_accounts
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (OLD.google = 0))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('carddav_accounts', OLD.id, 1);
             END;

-- trigger sync_carddav_accounts_insert
CREATE TRIGGER sync_carddav_accounts_insert AFTER INSERT ON carddav_accounts
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (NEW.google = 0))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('carddav_accounts', NEW.id, 0);
             END;

-- trigger sync_carddav_accounts_update
CREATE TRIGGER sync_carddav_accounts_update AFTER UPDATE OF id, google, server, username ON carddav_accounts
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 (((1) AND (OLD.google = 0)) AND (NOT ((1) AND (NEW.google = 0)) OR OLD.id IS NOT NEW.id))
                 OR (((1) AND (NEW.google = 0)) AND (NOT ((1) AND (OLD.google = 0)) OR OLD.id IS NOT NEW.id OR OLD.server IS NOT NEW.server
                     OR OLD.username IS NOT NEW.username))
             )
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'carddav_accounts', OLD.id, 1
                 WHERE ((1) AND (OLD.google = 0)) AND (NOT ((1) AND (NEW.google = 0)) OR OLD.id IS NOT NEW.id);
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'carddav_accounts', NEW.id, 0
                 WHERE ((1) AND (NEW.google = 0)) AND (NOT ((1) AND (OLD.google = 0)) OR OLD.id IS NOT NEW.id OR OLD.server IS NOT NEW.server
                     OR OLD.username IS NOT NEW.username);
             END;

-- trigger sync_carddav_books_delete
CREATE TRIGGER sync_carddav_books_delete AFTER DELETE ON carddav_books
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (EXISTS (SELECT 1 FROM carddav_accounts AS a WHERE a.id = OLD.account AND a.google = 0)))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('carddav_books', OLD.id, 1);
             END;

-- trigger sync_carddav_books_insert
CREATE TRIGGER sync_carddav_books_insert AFTER INSERT ON carddav_books
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (EXISTS (SELECT 1 FROM carddav_accounts AS a WHERE a.id = NEW.account AND a.google = 0)))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('carddav_books', NEW.id, 0);
             END;

-- trigger sync_carddav_books_update
CREATE TRIGGER sync_carddav_books_update AFTER UPDATE OF id, account, url, enabled ON carddav_books
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 (((1) AND (EXISTS (SELECT 1 FROM carddav_accounts AS a WHERE a.id = OLD.account AND a.google = 0))) AND (NOT ((1) AND (EXISTS (SELECT 1 FROM carddav_accounts AS a WHERE a.id = NEW.account AND a.google = 0))) OR OLD.id IS NOT NEW.id))
                 OR (((1) AND (EXISTS (SELECT 1 FROM carddav_accounts AS a WHERE a.id = NEW.account AND a.google = 0))) AND (NOT ((1) AND (EXISTS (SELECT 1 FROM carddav_accounts AS a WHERE a.id = OLD.account AND a.google = 0))) OR OLD.id IS NOT NEW.id OR OLD.account IS NOT NEW.account
                     OR OLD.url IS NOT NEW.url
                     OR OLD.enabled IS NOT NEW.enabled))
             )
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'carddav_books', OLD.id, 1
                 WHERE ((1) AND (EXISTS (SELECT 1 FROM carddav_accounts AS a WHERE a.id = OLD.account AND a.google = 0))) AND (NOT ((1) AND (EXISTS (SELECT 1 FROM carddav_accounts AS a WHERE a.id = NEW.account AND a.google = 0))) OR OLD.id IS NOT NEW.id);
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'carddav_books', NEW.id, 0
                 WHERE ((1) AND (EXISTS (SELECT 1 FROM carddav_accounts AS a WHERE a.id = NEW.account AND a.google = 0))) AND (NOT ((1) AND (EXISTS (SELECT 1 FROM carddav_accounts AS a WHERE a.id = OLD.account AND a.google = 0))) OR OLD.id IS NOT NEW.id OR OLD.account IS NOT NEW.account
                     OR OLD.url IS NOT NEW.url
                     OR OLD.enabled IS NOT NEW.enabled);
             END;

-- trigger sync_dav_accounts_delete
CREATE TRIGGER sync_dav_accounts_delete AFTER DELETE ON dav_accounts
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (COALESCE(json_extract(CASE WHEN json_valid(OLD.json) THEN OLD.json END, '$.google'), 0) = 0))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('dav_accounts', OLD.id, 1);
             END;

-- trigger sync_dav_accounts_insert
CREATE TRIGGER sync_dav_accounts_insert AFTER INSERT ON dav_accounts
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (COALESCE(json_extract(CASE WHEN json_valid(NEW.json) THEN NEW.json END, '$.google'), 0) = 0))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('dav_accounts', NEW.id, 0);
             END;

-- trigger sync_dav_accounts_update
CREATE TRIGGER sync_dav_accounts_update AFTER UPDATE OF id, json, server_url, username, display_name ON dav_accounts
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 (((1) AND (COALESCE(json_extract(CASE WHEN json_valid(OLD.json) THEN OLD.json END, '$.google'), 0) = 0)) AND (NOT ((1) AND (COALESCE(json_extract(CASE WHEN json_valid(NEW.json) THEN NEW.json END, '$.google'), 0) = 0)) OR OLD.id IS NOT NEW.id))
                 OR (((1) AND (COALESCE(json_extract(CASE WHEN json_valid(NEW.json) THEN NEW.json END, '$.google'), 0) = 0)) AND (NOT ((1) AND (COALESCE(json_extract(CASE WHEN json_valid(OLD.json) THEN OLD.json END, '$.google'), 0) = 0)) OR OLD.id IS NOT NEW.id OR OLD.server_url IS NOT NEW.server_url
                     OR OLD.username IS NOT NEW.username
                     OR OLD.display_name IS NOT NEW.display_name
                     OR json_extract(CASE WHEN json_valid(OLD.json) THEN OLD.json END, '$.sync_interval') IS NOT json_extract(CASE WHEN json_valid(NEW.json) THEN NEW.json END, '$.sync_interval')))
             )
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'dav_accounts', OLD.id, 1
                 WHERE ((1) AND (COALESCE(json_extract(CASE WHEN json_valid(OLD.json) THEN OLD.json END, '$.google'), 0) = 0)) AND (NOT ((1) AND (COALESCE(json_extract(CASE WHEN json_valid(NEW.json) THEN NEW.json END, '$.google'), 0) = 0)) OR OLD.id IS NOT NEW.id);
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'dav_accounts', NEW.id, 0
                 WHERE ((1) AND (COALESCE(json_extract(CASE WHEN json_valid(NEW.json) THEN NEW.json END, '$.google'), 0) = 0)) AND (NOT ((1) AND (COALESCE(json_extract(CASE WHEN json_valid(OLD.json) THEN OLD.json END, '$.google'), 0) = 0)) OR OLD.id IS NOT NEW.id OR OLD.server_url IS NOT NEW.server_url
                     OR OLD.username IS NOT NEW.username
                     OR OLD.display_name IS NOT NEW.display_name
                     OR json_extract(CASE WHEN json_valid(OLD.json) THEN OLD.json END, '$.sync_interval') IS NOT json_extract(CASE WHEN json_valid(NEW.json) THEN NEW.json END, '$.sync_interval'));
             END;

-- trigger sync_dav_calendars_delete
CREATE TRIGGER sync_dav_calendars_delete AFTER DELETE ON dav_calendars
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (EXISTS (SELECT 1 FROM dav_accounts AS a WHERE a.id = OLD.account
             AND COALESCE(json_extract(a.json, '$.google'), 0) = 0)))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('dav_calendars', OLD.id, 1);
             END;

-- trigger sync_dav_calendars_insert
CREATE TRIGGER sync_dav_calendars_insert AFTER INSERT ON dav_calendars
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (EXISTS (SELECT 1 FROM dav_accounts AS a WHERE a.id = NEW.account
             AND COALESCE(json_extract(a.json, '$.google'), 0) = 0)))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('dav_calendars', NEW.id, 0);
             END;

-- trigger sync_dav_calendars_update
CREATE TRIGGER sync_dav_calendars_update AFTER UPDATE OF id, account, url, enabled, json ON dav_calendars
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 (((1) AND (EXISTS (SELECT 1 FROM dav_accounts AS a WHERE a.id = OLD.account
             AND COALESCE(json_extract(a.json, '$.google'), 0) = 0))) AND (NOT ((1) AND (EXISTS (SELECT 1 FROM dav_accounts AS a WHERE a.id = NEW.account
             AND COALESCE(json_extract(a.json, '$.google'), 0) = 0))) OR OLD.id IS NOT NEW.id))
                 OR (((1) AND (EXISTS (SELECT 1 FROM dav_accounts AS a WHERE a.id = NEW.account
             AND COALESCE(json_extract(a.json, '$.google'), 0) = 0))) AND (NOT ((1) AND (EXISTS (SELECT 1 FROM dav_accounts AS a WHERE a.id = OLD.account
             AND COALESCE(json_extract(a.json, '$.google'), 0) = 0))) OR OLD.id IS NOT NEW.id OR OLD.account IS NOT NEW.account
                     OR OLD.url IS NOT NEW.url
                     OR OLD.enabled IS NOT NEW.enabled
                     OR json_extract(CASE WHEN json_valid(OLD.json) THEN OLD.json END, '$.tasks_enabled') IS NOT json_extract(CASE WHEN json_valid(NEW.json) THEN NEW.json END, '$.tasks_enabled')
                     OR json_extract(CASE WHEN json_valid(OLD.json) THEN OLD.json END, '$.local_color') IS NOT json_extract(CASE WHEN json_valid(NEW.json) THEN NEW.json END, '$.local_color')))
             )
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'dav_calendars', OLD.id, 1
                 WHERE ((1) AND (EXISTS (SELECT 1 FROM dav_accounts AS a WHERE a.id = OLD.account
             AND COALESCE(json_extract(a.json, '$.google'), 0) = 0))) AND (NOT ((1) AND (EXISTS (SELECT 1 FROM dav_accounts AS a WHERE a.id = NEW.account
             AND COALESCE(json_extract(a.json, '$.google'), 0) = 0))) OR OLD.id IS NOT NEW.id);
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'dav_calendars', NEW.id, 0
                 WHERE ((1) AND (EXISTS (SELECT 1 FROM dav_accounts AS a WHERE a.id = NEW.account
             AND COALESCE(json_extract(a.json, '$.google'), 0) = 0))) AND (NOT ((1) AND (EXISTS (SELECT 1 FROM dav_accounts AS a WHERE a.id = OLD.account
             AND COALESCE(json_extract(a.json, '$.google'), 0) = 0))) OR OLD.id IS NOT NEW.id OR OLD.account IS NOT NEW.account
                     OR OLD.url IS NOT NEW.url
                     OR OLD.enabled IS NOT NEW.enabled
                     OR json_extract(CASE WHEN json_valid(OLD.json) THEN OLD.json END, '$.tasks_enabled') IS NOT json_extract(CASE WHEN json_valid(NEW.json) THEN NEW.json END, '$.tasks_enabled')
                     OR json_extract(CASE WHEN json_valid(OLD.json) THEN OLD.json END, '$.local_color') IS NOT json_extract(CASE WHEN json_valid(NEW.json) THEN NEW.json END, '$.local_color'));
             END;

-- trigger sync_events_delete
CREATE TRIGGER sync_events_delete AFTER DELETE ON events
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (OLD.calendar = '' AND OLD.invite_uid = ''))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('events', OLD.id, 1);
             END;

-- trigger sync_events_insert
CREATE TRIGGER sync_events_insert AFTER INSERT ON events
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (NEW.calendar = '' AND NEW.invite_uid = ''))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('events', NEW.id, 0);
             END;

-- trigger sync_events_update
CREATE TRIGGER sync_events_update AFTER UPDATE OF id, calendar, invite_uid, title, notes, location, start_at, end_at, all_day, recurring, rrule, tzid, account, thread_id, message_id, recurrence_id, response, ics, alerts ON events
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 (((1) AND (OLD.calendar = '' AND OLD.invite_uid = '')) AND (NOT ((1) AND (NEW.calendar = '' AND NEW.invite_uid = '')) OR OLD.id IS NOT NEW.id))
                 OR (((1) AND (NEW.calendar = '' AND NEW.invite_uid = '')) AND (NOT ((1) AND (OLD.calendar = '' AND OLD.invite_uid = '')) OR OLD.id IS NOT NEW.id OR OLD.title IS NOT NEW.title
                     OR OLD.notes IS NOT NEW.notes
                     OR OLD.location IS NOT NEW.location
                     OR OLD.start_at IS NOT NEW.start_at
                     OR OLD.end_at IS NOT NEW.end_at
                     OR OLD.all_day IS NOT NEW.all_day
                     OR OLD.recurring IS NOT NEW.recurring
                     OR OLD.rrule IS NOT NEW.rrule
                     OR OLD.tzid IS NOT NEW.tzid
                     OR OLD.account IS NOT NEW.account
                     OR OLD.thread_id IS NOT NEW.thread_id
                     OR OLD.message_id IS NOT NEW.message_id
                     OR OLD.recurrence_id IS NOT NEW.recurrence_id
                     OR OLD.response IS NOT NEW.response
                     OR OLD.ics IS NOT NEW.ics
                     OR OLD.alerts IS NOT NEW.alerts))
             )
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'events', OLD.id, 1
                 WHERE ((1) AND (OLD.calendar = '' AND OLD.invite_uid = '')) AND (NOT ((1) AND (NEW.calendar = '' AND NEW.invite_uid = '')) OR OLD.id IS NOT NEW.id);
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'events', NEW.id, 0
                 WHERE ((1) AND (NEW.calendar = '' AND NEW.invite_uid = '')) AND (NOT ((1) AND (OLD.calendar = '' AND OLD.invite_uid = '')) OR OLD.id IS NOT NEW.id OR OLD.title IS NOT NEW.title
                     OR OLD.notes IS NOT NEW.notes
                     OR OLD.location IS NOT NEW.location
                     OR OLD.start_at IS NOT NEW.start_at
                     OR OLD.end_at IS NOT NEW.end_at
                     OR OLD.all_day IS NOT NEW.all_day
                     OR OLD.recurring IS NOT NEW.recurring
                     OR OLD.rrule IS NOT NEW.rrule
                     OR OLD.tzid IS NOT NEW.tzid
                     OR OLD.account IS NOT NEW.account
                     OR OLD.thread_id IS NOT NEW.thread_id
                     OR OLD.message_id IS NOT NEW.message_id
                     OR OLD.recurrence_id IS NOT NEW.recurrence_id
                     OR OLD.response IS NOT NEW.response
                     OR OLD.ics IS NOT NEW.ics
                     OR OLD.alerts IS NOT NEW.alerts);
             END;

-- trigger sync_openpgp_accounts_delete
CREATE TRIGGER sync_openpgp_accounts_delete AFTER DELETE ON openpgp_accounts
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local')))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('openpgp_accounts', OLD.account_id, 1);
             END;

-- trigger sync_openpgp_accounts_insert
CREATE TRIGGER sync_openpgp_accounts_insert AFTER INSERT ON openpgp_accounts
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local')))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('openpgp_accounts', NEW.account_id, 0);
             END;

-- trigger sync_openpgp_accounts_update
CREATE TRIGGER sync_openpgp_accounts_update AFTER UPDATE OF account_id, enabled ON openpgp_accounts
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 (((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local'))) AND (NOT ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local'))) OR OLD.account_id IS NOT NEW.account_id))
                 OR (((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local'))) AND (NOT ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local'))) OR OLD.account_id IS NOT NEW.account_id OR OLD.enabled IS NOT NEW.enabled))
             )
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'openpgp_accounts', OLD.account_id, 1
                 WHERE ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local'))) AND (NOT ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local'))) OR OLD.account_id IS NOT NEW.account_id);
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'openpgp_accounts', NEW.account_id, 0
                 WHERE ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local'))) AND (NOT ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local'))) OR OLD.account_id IS NOT NEW.account_id OR OLD.enabled IS NOT NEW.enabled);
             END;

-- trigger sync_openpgp_own_keys_delete
CREATE TRIGGER sync_openpgp_own_keys_delete AFTER DELETE ON openpgp_own_keys
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local')))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('openpgp_own_keys', OLD.fingerprint, 1);
             END;

-- trigger sync_openpgp_own_keys_insert
CREATE TRIGGER sync_openpgp_own_keys_insert AFTER INSERT ON openpgp_own_keys
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local')))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('openpgp_own_keys', NEW.fingerprint, 0);
             END;

-- trigger sync_openpgp_own_keys_update
CREATE TRIGGER sync_openpgp_own_keys_update AFTER UPDATE OF fingerprint, account_id, secret_key, is_default, added_at ON openpgp_own_keys
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 (((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local'))) AND (NOT ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local'))) OR OLD.fingerprint IS NOT NEW.fingerprint))
                 OR (((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local'))) AND (NOT ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local'))) OR OLD.fingerprint IS NOT NEW.fingerprint OR OLD.account_id IS NOT NEW.account_id
                     OR OLD.secret_key IS NOT NEW.secret_key
                     OR OLD.is_default IS NOT NEW.is_default
                     OR OLD.added_at IS NOT NEW.added_at))
             )
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'openpgp_own_keys', OLD.fingerprint, 1
                 WHERE ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local'))) AND (NOT ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local'))) OR OLD.fingerprint IS NOT NEW.fingerprint);
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'openpgp_own_keys', NEW.fingerprint, 0
                 WHERE ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local'))) AND (NOT ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local'))) OR OLD.fingerprint IS NOT NEW.fingerprint OR OLD.account_id IS NOT NEW.account_id
                     OR OLD.secret_key IS NOT NEW.secret_key
                     OR OLD.is_default IS NOT NEW.is_default
                     OR OLD.added_at IS NOT NEW.added_at);
             END;

-- trigger sync_openpgp_peer_keys_delete
CREATE TRIGGER sync_openpgp_peer_keys_delete AFTER DELETE ON openpgp_peer_keys
             WHEN (SELECT applying FROM sync_state) = 0 AND (1)
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('openpgp_peer_keys', json_array(OLD.addr, OLD.fingerprint), 1);
             END;

-- trigger sync_openpgp_peer_keys_insert
CREATE TRIGGER sync_openpgp_peer_keys_insert AFTER INSERT ON openpgp_peer_keys
             WHEN (SELECT applying FROM sync_state) = 0 AND (1)
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('openpgp_peer_keys', json_array(NEW.addr, NEW.fingerprint), 0);
             END;

-- trigger sync_openpgp_peer_keys_update
CREATE TRIGGER sync_openpgp_peer_keys_update AFTER UPDATE OF addr, fingerprint, public_key ON openpgp_peer_keys
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 ((1) AND (NOT (1) OR json_array(OLD.addr, OLD.fingerprint) IS NOT json_array(NEW.addr, NEW.fingerprint)))
                 OR ((1) AND (NOT (1) OR json_array(OLD.addr, OLD.fingerprint) IS NOT json_array(NEW.addr, NEW.fingerprint) OR OLD.public_key IS NOT NEW.public_key))
             )
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'openpgp_peer_keys', json_array(OLD.addr, OLD.fingerprint), 1
                 WHERE (1) AND (NOT (1) OR json_array(OLD.addr, OLD.fingerprint) IS NOT json_array(NEW.addr, NEW.fingerprint));
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'openpgp_peer_keys', json_array(NEW.addr, NEW.fingerprint), 0
                 WHERE (1) AND (NOT (1) OR json_array(OLD.addr, OLD.fingerprint) IS NOT json_array(NEW.addr, NEW.fingerprint) OR OLD.public_key IS NOT NEW.public_key);
             END;

-- trigger sync_openpgp_peer_keys_verified_delete
CREATE TRIGGER sync_openpgp_peer_keys_verified_delete AFTER DELETE ON openpgp_peer_keys
             WHEN (SELECT applying FROM sync_state) = 0 AND (1)
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('openpgp_peer_keys.verified', json_array(OLD.addr, OLD.fingerprint), 1);
             END;

-- trigger sync_openpgp_peer_keys_verified_insert
CREATE TRIGGER sync_openpgp_peer_keys_verified_insert AFTER INSERT ON openpgp_peer_keys
             WHEN (SELECT applying FROM sync_state) = 0 AND (1)
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('openpgp_peer_keys.verified', json_array(NEW.addr, NEW.fingerprint), 0);
             END;

-- trigger sync_openpgp_peer_keys_verified_update
CREATE TRIGGER sync_openpgp_peer_keys_verified_update AFTER UPDATE OF addr, fingerprint, verified ON openpgp_peer_keys
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 ((1) AND (NOT (1) OR json_array(OLD.addr, OLD.fingerprint) IS NOT json_array(NEW.addr, NEW.fingerprint)))
                 OR ((1) AND (NOT (1) OR json_array(OLD.addr, OLD.fingerprint) IS NOT json_array(NEW.addr, NEW.fingerprint) OR OLD.verified IS NOT NEW.verified))
             )
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'openpgp_peer_keys.verified', json_array(OLD.addr, OLD.fingerprint), 1
                 WHERE (1) AND (NOT (1) OR json_array(OLD.addr, OLD.fingerprint) IS NOT json_array(NEW.addr, NEW.fingerprint));
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'openpgp_peer_keys.verified', json_array(NEW.addr, NEW.fingerprint), 0
                 WHERE (1) AND (NOT (1) OR json_array(OLD.addr, OLD.fingerprint) IS NOT json_array(NEW.addr, NEW.fingerprint) OR OLD.verified IS NOT NEW.verified);
             END;

-- trigger sync_openpgp_sign_plain_delete
CREATE TRIGGER sync_openpgp_sign_plain_delete AFTER DELETE ON openpgp_sign_plain
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local')))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('openpgp_sign_plain', OLD.account_id, 1);
             END;

-- trigger sync_openpgp_sign_plain_insert
CREATE TRIGGER sync_openpgp_sign_plain_insert AFTER INSERT ON openpgp_sign_plain
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local')))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('openpgp_sign_plain', NEW.account_id, 0);
             END;

-- trigger sync_openpgp_sign_plain_update
CREATE TRIGGER sync_openpgp_sign_plain_update AFTER UPDATE OF account_id ON openpgp_sign_plain
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 (((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local'))) AND (NOT ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local'))) OR OLD.account_id IS NOT NEW.account_id))
                 OR (((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local'))) AND (NOT ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local'))) OR OLD.account_id IS NOT NEW.account_id))
             )
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'openpgp_sign_plain', OLD.account_id, 1
                 WHERE ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local'))) AND (NOT ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local'))) OR OLD.account_id IS NOT NEW.account_id);
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'openpgp_sign_plain', NEW.account_id, 0
                 WHERE ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local'))) AND (NOT ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local'))) OR OLD.account_id IS NOT NEW.account_id);
             END;

-- trigger sync_settings_delete
CREATE TRIGGER sync_settings_delete AFTER DELETE ON settings
             WHEN (SELECT applying FROM sync_state) = 0 AND (1)
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('settings', OLD.key, 1);
             END;

-- trigger sync_settings_insert
CREATE TRIGGER sync_settings_insert AFTER INSERT ON settings
             WHEN (SELECT applying FROM sync_state) = 0 AND (1)
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('settings', NEW.key, 0);
             END;

-- trigger sync_settings_proxy_password_delete
CREATE TRIGGER sync_settings_proxy_password_delete AFTER DELETE ON settings
             WHEN (SELECT applying FROM sync_state) = 0 AND (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.password') END, '') IS NOT NULL)) AND (OLD.key = 'proxy'))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('settings.proxy_password', OLD.key, 1);
             END;

-- trigger sync_settings_proxy_password_insert
CREATE TRIGGER sync_settings_proxy_password_insert AFTER INSERT ON settings
             WHEN (SELECT applying FROM sync_state) = 0 AND (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.password') END, '') IS NOT NULL)) AND (NEW.key = 'proxy'))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('settings.proxy_password', NEW.key, 0);
             END;

-- trigger sync_settings_proxy_password_update
CREATE TRIGGER sync_settings_proxy_password_update AFTER UPDATE OF key, value ON settings
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 ((((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.password') END, '') IS NOT NULL)) AND (OLD.key = 'proxy')) AND (NOT (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.password') END, '') IS NOT NULL)) AND (NEW.key = 'proxy')) OR OLD.key IS NOT NEW.key))
                 OR ((((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.password') END, '') IS NOT NULL)) AND (NEW.key = 'proxy')) AND (NOT (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.password') END, '') IS NOT NULL)) AND (OLD.key = 'proxy')) OR OLD.key IS NOT NEW.key OR NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.password') END, '') IS NOT NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.password') END, '')))
             )
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'settings.proxy_password', OLD.key, 1
                 WHERE (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.password') END, '') IS NOT NULL)) AND (OLD.key = 'proxy')) AND (NOT (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.password') END, '') IS NOT NULL)) AND (NEW.key = 'proxy')) OR OLD.key IS NOT NEW.key);
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'settings.proxy_password', NEW.key, 0
                 WHERE (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.password') END, '') IS NOT NULL)) AND (NEW.key = 'proxy')) AND (NOT (((1) AND (NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.password') END, '') IS NOT NULL)) AND (OLD.key = 'proxy')) OR OLD.key IS NOT NEW.key OR NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.password') END, '') IS NOT NULLIF(CASE WHEN typeof(json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.password')) = 'text' THEN json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.password') END, ''));
             END;

-- trigger sync_settings_update
CREATE TRIGGER sync_settings_update AFTER UPDATE OF key, value ON settings
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 ((1) AND (NOT (1) OR OLD.key IS NOT NEW.key))
                 OR ((1) AND (NOT (1) OR OLD.key IS NOT NEW.key OR CASE WHEN OLD.key = 'proxy' THEN json_array(json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.mode'), json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.host'), json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.port'), json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.username'), json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.type')) ELSE OLD.value END IS NOT CASE WHEN NEW.key = 'proxy' THEN json_array(json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.mode'), json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.host'), json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.port'), json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.username'), json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.type')) ELSE NEW.value END))
             )
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'settings', OLD.key, 1
                 WHERE (1) AND (NOT (1) OR OLD.key IS NOT NEW.key);
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'settings', NEW.key, 0
                 WHERE (1) AND (NOT (1) OR OLD.key IS NOT NEW.key OR CASE WHEN OLD.key = 'proxy' THEN json_array(json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.mode'), json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.host'), json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.port'), json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.username'), json_extract(CASE WHEN json_valid(OLD.value) THEN OLD.value END, '$.type')) ELSE OLD.value END IS NOT CASE WHEN NEW.key = 'proxy' THEN json_array(json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.mode'), json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.host'), json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.port'), json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.username'), json_extract(CASE WHEN json_valid(NEW.value) THEN NEW.value END, '$.type')) ELSE NEW.value END);
             END;

-- trigger sync_subscriptions_delete
CREATE TRIGGER sync_subscriptions_delete AFTER DELETE ON subscriptions
             WHEN (SELECT applying FROM sync_state) = 0 AND (1)
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('subscriptions', OLD.id, 1);
             END;

-- trigger sync_subscriptions_insert
CREATE TRIGGER sync_subscriptions_insert AFTER INSERT ON subscriptions
             WHEN (SELECT applying FROM sync_state) = 0 AND (1)
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('subscriptions', NEW.id, 0);
             END;

-- trigger sync_subscriptions_update
CREATE TRIGGER sync_subscriptions_update AFTER UPDATE OF id, account, url, title, enabled ON subscriptions
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 ((1) AND (NOT (1) OR OLD.id IS NOT NEW.id))
                 OR ((1) AND (NOT (1) OR OLD.id IS NOT NEW.id OR OLD.account IS NOT NEW.account
                     OR OLD.url IS NOT NEW.url
                     OR OLD.title IS NOT NEW.title
                     OR OLD.enabled IS NOT NEW.enabled))
             )
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'subscriptions', OLD.id, 1
                 WHERE (1) AND (NOT (1) OR OLD.id IS NOT NEW.id);
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'subscriptions', NEW.id, 0
                 WHERE (1) AND (NOT (1) OR OLD.id IS NOT NEW.id OR OLD.account IS NOT NEW.account
                     OR OLD.url IS NOT NEW.url
                     OR OLD.title IS NOT NEW.title
                     OR OLD.enabled IS NOT NEW.enabled);
             END;

-- trigger sync_task_lists_delete
CREATE TRIGGER sync_task_lists_delete AFTER DELETE ON task_lists
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (instr(OLD.id, 'caldav:') <> 1 AND instr(OLD.id, 'google-tasklist-') <> 1))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('task_lists', OLD.id, 1);
             END;

-- trigger sync_task_lists_insert
CREATE TRIGGER sync_task_lists_insert AFTER INSERT ON task_lists
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (instr(NEW.id, 'caldav:') <> 1 AND instr(NEW.id, 'google-tasklist-') <> 1))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('task_lists', NEW.id, 0);
             END;

-- trigger sync_task_lists_update
CREATE TRIGGER sync_task_lists_update AFTER UPDATE OF id, title, sort_order ON task_lists
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 (((1) AND (instr(OLD.id, 'caldav:') <> 1 AND instr(OLD.id, 'google-tasklist-') <> 1)) AND (NOT ((1) AND (instr(NEW.id, 'caldav:') <> 1 AND instr(NEW.id, 'google-tasklist-') <> 1)) OR OLD.id IS NOT NEW.id))
                 OR (((1) AND (instr(NEW.id, 'caldav:') <> 1 AND instr(NEW.id, 'google-tasklist-') <> 1)) AND (NOT ((1) AND (instr(OLD.id, 'caldav:') <> 1 AND instr(OLD.id, 'google-tasklist-') <> 1)) OR OLD.id IS NOT NEW.id OR OLD.title IS NOT NEW.title
                     OR OLD.sort_order IS NOT NEW.sort_order))
             )
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'task_lists', OLD.id, 1
                 WHERE ((1) AND (instr(OLD.id, 'caldav:') <> 1 AND instr(OLD.id, 'google-tasklist-') <> 1)) AND (NOT ((1) AND (instr(NEW.id, 'caldav:') <> 1 AND instr(NEW.id, 'google-tasklist-') <> 1)) OR OLD.id IS NOT NEW.id);
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'task_lists', NEW.id, 0
                 WHERE ((1) AND (instr(NEW.id, 'caldav:') <> 1 AND instr(NEW.id, 'google-tasklist-') <> 1)) AND (NOT ((1) AND (instr(OLD.id, 'caldav:') <> 1 AND instr(OLD.id, 'google-tasklist-') <> 1)) OR OLD.id IS NOT NEW.id OR OLD.title IS NOT NEW.title
                     OR OLD.sort_order IS NOT NEW.sort_order);
             END;

-- trigger sync_tasks_delete
CREATE TRIGGER sync_tasks_delete AFTER DELETE ON tasks
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (instr(OLD.list_id, 'caldav:') <> 1 AND instr(OLD.list_id, 'google-tasklist-') <> 1))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('tasks', OLD.id, 1);
             END;

-- trigger sync_tasks_insert
CREATE TRIGGER sync_tasks_insert AFTER INSERT ON tasks
             WHEN (SELECT applying FROM sync_state) = 0 AND ((1) AND (instr(NEW.list_id, 'caldav:') <> 1 AND instr(NEW.list_id, 'google-tasklist-') <> 1))
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) VALUES ('tasks', NEW.id, 0);
             END;

-- trigger sync_tasks_update
CREATE TRIGGER sync_tasks_update AFTER UPDATE OF id, list_id, title, notes, due_at, completed_at, sort_order, account, thread_id, message_id, json ON tasks
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 (((1) AND (instr(OLD.list_id, 'caldav:') <> 1 AND instr(OLD.list_id, 'google-tasklist-') <> 1)) AND (NOT ((1) AND (instr(NEW.list_id, 'caldav:') <> 1 AND instr(NEW.list_id, 'google-tasklist-') <> 1)) OR OLD.id IS NOT NEW.id))
                 OR (((1) AND (instr(NEW.list_id, 'caldav:') <> 1 AND instr(NEW.list_id, 'google-tasklist-') <> 1)) AND (NOT ((1) AND (instr(OLD.list_id, 'caldav:') <> 1 AND instr(OLD.list_id, 'google-tasklist-') <> 1)) OR OLD.id IS NOT NEW.id OR OLD.list_id IS NOT NEW.list_id
                     OR OLD.title IS NOT NEW.title
                     OR OLD.notes IS NOT NEW.notes
                     OR OLD.due_at IS NOT NEW.due_at
                     OR OLD.completed_at IS NOT NEW.completed_at
                     OR OLD.sort_order IS NOT NEW.sort_order
                     OR OLD.account IS NOT NEW.account
                     OR OLD.thread_id IS NOT NEW.thread_id
                     OR OLD.message_id IS NOT NEW.message_id
                     OR json_extract(CASE WHEN json_valid(OLD.json) THEN OLD.json END, '$.due_has_time') IS NOT json_extract(CASE WHEN json_valid(NEW.json) THEN NEW.json END, '$.due_has_time')))
             )
             BEGIN
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'tasks', OLD.id, 1
                 WHERE ((1) AND (instr(OLD.list_id, 'caldav:') <> 1 AND instr(OLD.list_id, 'google-tasklist-') <> 1)) AND (NOT ((1) AND (instr(NEW.list_id, 'caldav:') <> 1 AND instr(NEW.list_id, 'google-tasklist-') <> 1)) OR OLD.id IS NOT NEW.id);
                 INSERT INTO sync_changes (source, row_key, deleted) SELECT 'tasks', NEW.id, 0
                 WHERE ((1) AND (instr(NEW.list_id, 'caldav:') <> 1 AND instr(NEW.list_id, 'google-tasklist-') <> 1)) AND (NOT ((1) AND (instr(OLD.list_id, 'caldav:') <> 1 AND instr(OLD.list_id, 'google-tasklist-') <> 1)) OR OLD.id IS NOT NEW.id OR OLD.list_id IS NOT NEW.list_id
                     OR OLD.title IS NOT NEW.title
                     OR OLD.notes IS NOT NEW.notes
                     OR OLD.due_at IS NOT NEW.due_at
                     OR OLD.completed_at IS NOT NEW.completed_at
                     OR OLD.sort_order IS NOT NEW.sort_order
                     OR OLD.account IS NOT NEW.account
                     OR OLD.thread_id IS NOT NEW.thread_id
                     OR OLD.message_id IS NOT NEW.message_id
                     OR json_extract(CASE WHEN json_valid(OLD.json) THEN OLD.json END, '$.due_has_time') IS NOT json_extract(CASE WHEN json_valid(NEW.json) THEN NEW.json END, '$.due_has_time'));
             END;
