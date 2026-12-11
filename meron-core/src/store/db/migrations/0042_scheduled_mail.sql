-- Mail queued to send later. The account is not a foreign key: removing one
-- leaves its messages for the user to recover (see the trigger below).
CREATE TABLE scheduled_mail (
    id TEXT PRIMARY KEY,
    send_at INTEGER NOT NULL,
    retry_at INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'queued',
    detail TEXT NOT NULL DEFAULT '',
    account TEXT NOT NULL,
    recipients TEXT NOT NULL,
    subject TEXT NOT NULL,
    payload TEXT NOT NULL,
    retry_count INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX scheduled_mail_due ON scheduled_mail(status, retry_at, send_at);

-- Drafts a scheduled message was made from, to discard once it is queued.
CREATE TABLE scheduled_draft_cleanup (
    account TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    draft_id TEXT NOT NULL,
    retry_at INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (account, draft_id)
);

-- A removed account's queue can no longer send. Mail that already went out
-- (partial, or waiting on or missing its Sent copy) stays what it is.
CREATE TRIGGER scheduled_mail_account_deleted AFTER DELETE ON accounts BEGIN
    UPDATE scheduled_mail
       SET status = CASE WHEN status = 'sending' THEN 'uncertain' ELSE 'orphaned' END,
           retry_at = 0
     WHERE account = OLD.id AND status NOT IN ('partial', 'filing', 'unsaved');
END;
