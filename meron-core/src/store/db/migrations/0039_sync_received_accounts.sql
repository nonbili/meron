-- Accounts created on this device by applying a remote device-sync record.
-- Cleared when the account is removed, reconnected/signed in locally, or
-- device sync is disabled.
CREATE TABLE sync_received_accounts (
    account TEXT PRIMARY KEY NOT NULL
) WITHOUT ROWID;
