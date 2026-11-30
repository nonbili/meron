//! Device sync groundwork. The capture queue contains row identifiers only.
use anyhow::Result;
use rusqlite::Connection;

pub(super) fn run(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE sync_records (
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
        CREATE TABLE sync_changes (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            source TEXT NOT NULL,
            row_key TEXT NOT NULL,
            deleted INTEGER NOT NULL CHECK (deleted IN (0, 1))
        );
        CREATE TABLE sync_state (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            applying INTEGER NOT NULL DEFAULT 0 CHECK (applying IN (0, 1))
        );
        INSERT INTO sync_state (id) VALUES (1);
        CREATE TABLE pending_secret_writes (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            kind TEXT NOT NULL,
            row_key TEXT NOT NULL,
            sealed_value BLOB
        );
        CREATE TABLE sync_devices (
            id TEXT PRIMARY KEY NOT NULL,
            name TEXT NOT NULL DEFAULT '',
            platform TEXT NOT NULL DEFAULT '',
            last_segment INTEGER NOT NULL DEFAULT 0
        );
        -- Accounts created on this device by applying a remote device-sync
        -- record. Cleared when the account is removed, reconnected/signed in
        -- locally, or device sync is disabled.
        CREATE TABLE sync_received_accounts (
            account TEXT PRIMARY KEY NOT NULL
        ) WITHOUT ROWID;",
    )?;

    let proxy_fields = &["mode", "host", "port", "username", "type"];
    let mut setting = Capture::new("settings", "key", "key", &[]);
    setting.fields.push((
        "value",
        format!(
            "CASE WHEN {{row}}.key = 'proxy' THEN json_array({}) ELSE {{row}}.value END",
            proxy_fields
                .iter()
                .map(|field| extract("value", field))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    ));
    setting.install(conn)?;
    Capture::new("settings", "key", "key", &[])
        .source("settings.proxy_password")
        .password("value", "password")
        .scope("{row}.key = 'proxy'")
        .install(conn)?;

    let account_scope = "{row}.engine IN ('mail', 'rss')";
    let mut account = Capture::new(
        "accounts",
        "id",
        "id, engine",
        &[
            "engine",
            "provider",
            "email",
            "display_name",
            "sender_name",
            "sort_order",
        ],
    )
    .json("config", &["proxy.host", "proxy.port", "proxy.username"])
    .scope(account_scope);
    // An OAuth refresh rewrites the full config. Older configs can omit
    // fields that the credential loader fills with these defaults.
    for (field, default) in [
        ("host", "''"),
        ("port", "993"),
        ("user", "''"),
        ("tls", "1"),
        ("starttls", "0"),
        ("smtp_host", "''"),
        ("smtp_port", "587"),
        ("smtp_tls", "1"),
        ("smtp_starttls", "0"),
        ("auth_type", "'password'"),
        ("oauth_client_id", "''"),
        ("oauth_token_url", "''"),
        ("oauth_scope", "''"),
        ("proxy.mode", "'global'"),
    ] {
        let value = extract("config", field);
        account
            .fields
            .push(("config", format!("COALESCE({value}, {default})")));
    }
    for field in ["cert_pin", "smtp_cert_pin"] {
        let value = extract("config", field);
        account
            .fields
            .push(("config", format!("NULLIF(lower(trim({value})), '')")));
    }
    account.install(conn)?;
    let mut prefs = Capture::new("accounts", "id", "id, engine", &[])
        .source("accounts.prefs")
        .json(
            "prefs",
            &[
                "load_remote_images",
                "included_in_unified",
                "paused",
                "conversation_html",
                "save_sent_copy",
                "rss_sync_interval_minutes",
                "aliases",
                "signature",
                "color",
            ],
        )
        .scope(account_scope);
    prefs.fields.push((
        "prefs",
        format!(
            "CASE WHEN {} = 'preset' THEN {} END",
            extract("prefs", "chat_wallpaper.kind"),
            extract("prefs", "chat_wallpaper.presetId")
        ),
    ));
    prefs.install(conn)?;
    Capture::new("accounts", "id", "id, engine", &[])
        .source("accounts.proxy_password")
        .password("config", "proxy.password")
        .scope(account_scope)
        .install(conn)?;

    // Google grants and their discovered collections are device-local.
    let dav_scope = format!("COALESCE({}, 0) = 0", extract("json", "google"));
    Capture::new(
        "dav_accounts",
        "id",
        "id, json",
        &["server_url", "username", "display_name"],
    )
    .json("json", &["sync_interval"])
    .scope(&dav_scope)
    .install(conn)?;
    Capture::new(
        "dav_calendars",
        "id",
        "id, account",
        &["account", "url", "enabled"],
    )
    .json("json", &["tasks_enabled", "local_color"])
    .scope(
        "EXISTS (SELECT 1 FROM dav_accounts AS a WHERE a.id = {row}.account
             AND COALESCE(json_extract(a.json, '$.google'), 0) = 0)",
    )
    .install(conn)?;
    Capture::new(
        "carddav_accounts",
        "id",
        "id, google",
        &["server", "username"],
    )
    .scope("{row}.google = 0")
    .install(conn)?;
    Capture::new(
        "carddav_books",
        "id",
        "id, account",
        &["account", "url", "enabled"],
    )
    .scope(
        "EXISTS (SELECT 1 FROM carddav_accounts AS a WHERE a.id = {row}.account AND a.google = 0)",
    )
    .install(conn)?;

    Capture::new(
        "subscriptions",
        "id",
        "id",
        &["account", "url", "title", "enabled"],
    )
    .install(conn)?;
    let local_list = "instr({row}.id, 'caldav:') <> 1 AND instr({row}.id, 'google-tasklist-') <> 1";
    Capture::new("task_lists", "id", "id", &["title", "sort_order"])
        .scope(local_list)
        .install(conn)?;
    Capture::new(
        "tasks",
        "id",
        "id, list_id",
        &[
            "list_id",
            "title",
            "notes",
            "due_at",
            "completed_at",
            "sort_order",
            "account",
            "thread_id",
            "message_id",
        ],
    )
    .json("json", &["due_has_time"])
    .scope(&local_list.replace("{row}.id", "{row}.list_id"))
    .install(conn)?;
    Capture::new(
        "events",
        "id",
        "id, calendar, invite_uid",
        &[
            "title",
            "notes",
            "location",
            "start_at",
            "end_at",
            "all_day",
            "recurring",
            "rrule",
            "tzid",
            "account",
            "thread_id",
            "message_id",
            "recurrence_id",
            "response",
            "ics",
            "alerts",
        ],
    )
    .scope("{row}.calendar = '' AND {row}.invite_uid = ''")
    .install(conn)?;

    let pgp_scope = "NOT EXISTS (SELECT 1 FROM accounts AS a
        WHERE a.id = {row}.account_id AND a.engine = 'local')";
    Capture::new("openpgp_accounts", "account_id", "account_id", &["enabled"])
        .scope(pgp_scope)
        .install(conn)?;
    Capture::new("openpgp_sign_plain", "account_id", "account_id", &[])
        .scope(pgp_scope)
        .install(conn)?;
    Capture::new(
        "openpgp_own_keys",
        "fingerprint",
        "fingerprint, account_id",
        &["account_id", "secret_key", "is_default", "added_at"],
    )
    .scope(pgp_scope)
    .install(conn)?;
    let peer_key = "json_array({row}.addr, {row}.fingerprint)";
    for (source, columns) in [
        ("openpgp_peer_keys", &["public_key"][..]),
        ("openpgp_peer_keys.verified", &["verified"][..]),
    ] {
        Capture::new("openpgp_peer_keys", peer_key, "addr, fingerprint", columns)
            .source(source)
            .install(conn)?;
    }
    Capture::new("account_secrets", "account_id", "account_id", &[])
        .password("blob", "password")
        .scope(pgp_scope)
        .install(conn)?;
    Ok(())
}

fn extract(column: &str, field: &str) -> String {
    format!(
        "json_extract(CASE WHEN json_valid({{row}}.{column}) THEN {{row}}.{column} END, '$.{field}')"
    )
}

/// A frozen description of the capture triggers shipped in schema 38.
/// Transitioning out of scope marks the old key deleted. Transitioning into
/// scope marks the new key even if its other fields stayed the same.
struct Capture<'a> {
    table: &'a str,
    source: &'a str,
    key: String,
    identity_columns: &'a str,
    scope: String,
    fields: Vec<(&'a str, String)>,
}

impl<'a> Capture<'a> {
    fn new(table: &'a str, key: &str, identity_columns: &'a str, columns: &[&'a str]) -> Self {
        let key = if key.contains("{row}") {
            key.to_owned()
        } else {
            format!("{{row}}.{key}")
        };
        Self {
            table,
            source: table,
            key,
            identity_columns,
            scope: "1".into(),
            fields: columns
                .iter()
                .map(|&column| (column, format!("{{row}}.{column}")))
                .collect(),
        }
    }

    fn source(mut self, source: &'a str) -> Self {
        self.source = source;
        self
    }

    fn scope(mut self, scope: &str) -> Self {
        self.scope = format!("({}) AND ({scope})", self.scope);
        self
    }

    fn json(mut self, column: &'a str, fields: &[&str]) -> Self {
        self.fields
            .extend(fields.iter().map(|field| (column, extract(column, field))));
        self
    }

    fn password(mut self, column: &'a str, field: &str) -> Self {
        let password = extract(column, field);
        let typed =
            format!("NULLIF(CASE WHEN typeof({password}) = 'text' THEN {password} END, '')");
        self.fields.push((column, typed.clone()));
        self.scope(&format!("{typed} IS NOT NULL"))
    }

    fn install(self, conn: &Connection) -> Result<()> {
        let table = self.table;
        let source = self.source;
        let name = source.replace('.', "_");
        let old_key = self.key.replace("{row}", "OLD");
        let new_key = self.key.replace("{row}", "NEW");
        let old_scope = self.scope.replace("{row}", "OLD");
        let new_scope = self.scope.replace("{row}", "NEW");
        let fields = self
            .fields
            .iter()
            .map(|(_, expression)| {
                format!(
                    "{} IS NOT {}",
                    expression.replace("{row}", "OLD"),
                    expression.replace("{row}", "NEW")
                )
            })
            .collect::<Vec<_>>();
        let changed = fields.join("\n                     OR ");
        let new_change = if changed.is_empty() {
            String::new()
        } else {
            format!(" OR {changed}")
        };
        let mut columns: Vec<_> = self.identity_columns.split(", ").collect();
        for &(column, _) in &self.fields {
            if !columns.contains(&column) {
                columns.push(column);
            }
        }
        let update = columns.join(", ");
        let guard = "(SELECT applying FROM sync_state) = 0";
        let queue = "INSERT INTO sync_changes (source, row_key, deleted)";
        conn.execute_batch(&format!(
            "CREATE TRIGGER sync_{name}_insert AFTER INSERT ON {table}
             WHEN {guard} AND ({new_scope})
             BEGIN
                 {queue} VALUES ('{source}', {new_key}, 0);
             END;
             CREATE TRIGGER sync_{name}_delete AFTER DELETE ON {table}
             WHEN {guard} AND ({old_scope})
             BEGIN
                 {queue} VALUES ('{source}', {old_key}, 1);
             END;
             CREATE TRIGGER sync_{name}_update AFTER UPDATE OF {update} ON {table}
             WHEN {guard} AND (
                 (({old_scope}) AND (NOT ({new_scope}) OR {old_key} IS NOT {new_key}))
                 OR (({new_scope}) AND (NOT ({old_scope}) OR {old_key} IS NOT {new_key}{new_change}))
             )
             BEGIN
                 {queue} SELECT '{source}', {old_key}, 1
                 WHERE ({old_scope}) AND (NOT ({new_scope}) OR {old_key} IS NOT {new_key});
                 {queue} SELECT '{source}', {new_key}, 0
                 WHERE ({new_scope}) AND (NOT ({old_scope}) OR {old_key} IS NOT {new_key}{new_change});
             END;"
        ))?;
        Ok(())
    }
}
