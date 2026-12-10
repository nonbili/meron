-- The folder a feed is filed in within its RSS account; empty for none.
ALTER TABLE subscriptions ADD COLUMN folder TEXT NOT NULL DEFAULT '';

-- A feed's folder follows it to the user's other devices.
DROP TRIGGER IF EXISTS sync_subscriptions_update;
CREATE TRIGGER sync_subscriptions_update AFTER UPDATE OF id, account, url, title, enabled, folder ON subscriptions
WHEN (SELECT applying FROM sync_state) = 0 AND (
    ((1) AND (NOT (1) OR OLD.id IS NOT NEW.id))
    OR ((1) AND (NOT (1) OR OLD.id IS NOT NEW.id OR OLD.account IS NOT NEW.account
                 OR OLD.url IS NOT NEW.url
                 OR OLD.title IS NOT NEW.title
                 OR OLD.enabled IS NOT NEW.enabled
                 OR OLD.folder IS NOT NEW.folder))
)
BEGIN
    INSERT INTO sync_changes (source, row_key, deleted) SELECT 'subscriptions', OLD.id, 1
    WHERE (1) AND (NOT (1) OR OLD.id IS NOT NEW.id);
    INSERT INTO sync_changes (source, row_key, deleted) SELECT 'subscriptions', NEW.id, 0
    WHERE (1) AND (NOT (1) OR OLD.id IS NOT NEW.id OR OLD.account IS NOT NEW.account
                   OR OLD.url IS NOT NEW.url
                   OR OLD.title IS NOT NEW.title
                   OR OLD.enabled IS NOT NEW.enabled
                   OR OLD.folder IS NOT NEW.folder);
END;
