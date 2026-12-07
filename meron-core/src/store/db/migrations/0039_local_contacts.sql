-- The address book kept on this device: whole vCards, with the fields
-- Meron lists and matches by read out of them.
CREATE TABLE IF NOT EXISTS local_contacts (
    id TEXT PRIMARY KEY,
    version TEXT NOT NULL,
    vcard TEXT NOT NULL,
    name TEXT NOT NULL,
    emails TEXT NOT NULL,
    note TEXT NOT NULL DEFAULT ''
);
