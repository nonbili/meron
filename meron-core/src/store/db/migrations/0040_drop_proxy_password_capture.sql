-- Proxy settings stay on each device, so their passwords are no longer
-- captured for device sync.
DROP TRIGGER IF EXISTS sync_settings_proxy_password_insert;
DROP TRIGGER IF EXISTS sync_settings_proxy_password_delete;
DROP TRIGGER IF EXISTS sync_settings_proxy_password_update;
DROP TRIGGER IF EXISTS sync_accounts_proxy_password_insert;
DROP TRIGGER IF EXISTS sync_accounts_proxy_password_delete;
DROP TRIGGER IF EXISTS sync_accounts_proxy_password_update;
