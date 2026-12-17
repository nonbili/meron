-- Own keys added beside an account's default one, for the addresses they list
-- (nonbili/meron#329). Replaced keys stay 0: they only open old mail.
ALTER TABLE openpgp_own_keys ADD COLUMN for_alias INTEGER NOT NULL DEFAULT 0;

-- The mark follows the key to the user's other devices.
DROP TRIGGER IF EXISTS sync_openpgp_own_keys_update;
CREATE TRIGGER sync_openpgp_own_keys_update AFTER UPDATE OF fingerprint, account_id, secret_key, is_default, added_at, for_alias ON openpgp_own_keys
             WHEN (SELECT applying FROM sync_state) = 0 AND (
                 (((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local'))) AND (NOT ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local'))) OR OLD.fingerprint IS NOT NEW.fingerprint))
                 OR (((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = NEW.account_id AND a.engine = 'local'))) AND (NOT ((1) AND (NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = OLD.account_id AND a.engine = 'local'))) OR OLD.fingerprint IS NOT NEW.fingerprint OR OLD.account_id IS NOT NEW.account_id
                     OR OLD.secret_key IS NOT NEW.secret_key
                     OR OLD.is_default IS NOT NEW.is_default
                     OR OLD.added_at IS NOT NEW.added_at
                     OR OLD.for_alias IS NOT NEW.for_alias))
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
                     OR OLD.added_at IS NOT NEW.added_at
                     OR OLD.for_alias IS NOT NEW.for_alias);
             END;
