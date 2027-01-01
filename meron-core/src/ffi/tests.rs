use super::*;
use std::ffi::CStr;
use std::sync::Mutex;

static CAPTURED_EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static EVENT_CALLBACK_TEST_LOCK: Mutex<()> = Mutex::new(());
/// Held by tests that set or depend on the process-wide mobile config.
static MOBILE_CONFIG_TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn idle_retries_back_off_to_a_limit() {
    let waits: Vec<u64> = [0, 1, 2, 4, 5, 60]
        .into_iter()
        .map(|failures| idle_retry_delay(failures).as_secs())
        .collect();
    assert_eq!(waits, [15, 30, 60, 240, 300, 300]);
}

/// A paused account's watch says so, for its loop to wait: it used to come
/// back at once, again and again.
#[test]
fn a_paused_account_is_not_watched() {
    let _config = MOBILE_CONFIG_TEST_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!("meron-paused-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let data_dir = dir.to_str().unwrap();
    {
        let conn = mobile_db(data_dir).unwrap();
        conn.execute(
            "INSERT INTO accounts(id, engine, provider, email, config)
                 VALUES('me', 'mail', 'custom', 'me@example.com', '{}')",
            [],
        )
        .unwrap();
        crate::store::set_account_pref(&conn, "me", "paused", true).unwrap();
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let stop = AtomicBool::new(false);
    let end = runtime
        .block_on(mobile_idle_once(data_dir, "me", "INBOX", &stop, &mut false))
        .unwrap();
    assert_eq!(end, WatchEnd::Paused);
    let _ = std::fs::remove_dir_all(&dir);
}

unsafe extern "C" fn capture_event(event_json: *const c_char, _user_data: *mut c_void) {
    assert!(!event_json.is_null());
    let value = unsafe { CStr::from_ptr(event_json) }
        .to_string_lossy()
        .into_owned();
    CAPTURED_EVENTS.lock().unwrap().push(value);
}

unsafe fn take_owned_string(ptr: *mut c_char) -> String {
    assert!(!ptr.is_null());
    let value = unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned();
    unsafe { meron_core_string_free(ptr) };
    value
}

#[test]
fn ffi_exposes_protocol_version() {
    assert_eq!(meron_core_protocol_version(), PROTOCOL_VERSION);
}

#[test]
fn ffi_ready_json_contains_protocol() {
    let raw = unsafe { take_owned_string(meron_core_ready_json()) };
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(value["protocol"], PROTOCOL_VERSION);
}

#[test]
fn ffi_ping_json_contains_pong() {
    let raw = unsafe { take_owned_string(meron_core_ping_json()) };
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(value["pong"], true);
    assert_eq!(value["protocol"], PROTOCOL_VERSION);
}

#[test]
fn ffi_invoke_json_wraps_ping() {
    let _guard = MOBILE_CONFIG_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let request = CString::new(r#"{"id":5,"method":"ping"}"#).unwrap();
    let raw = unsafe { take_owned_string(meron_core_invoke_json(request.as_ptr())) };
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(value["id"], 5);
    assert_eq!(value["result"]["pong"], true);
    assert_eq!(value["result"]["protocol"], PROTOCOL_VERSION);
}

#[test]
fn ffi_invoke_json_handles_null() {
    let raw = unsafe { take_owned_string(meron_core_invoke_json(ptr::null())) };
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert!(value["error"]["message"].as_str().unwrap().contains("null"));
}

#[test]
fn an_account_added_while_the_app_is_open_is_watched() {
    let _guard = MOBILE_CONFIG_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = std::env::temp_dir().join(format!("meron-added-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    configure_mobile_core(dir.to_str().unwrap(), None);
    FOREGROUND_SESSION.store(true, Ordering::SeqCst);
    let added = invoke_mobile_request_json(
        r#"{"id":1,"method":"account.addPassword","params":{"validate":false,"email":"new@example.com","imap_host":"127.0.0.1","imap_port":1,"smtp_host":"127.0.0.1","smtp_port":1,"username":"new@example.com","password":"secret","tls":true}}"#,
    );
    assert!(added.get("error").is_none(), "{added}");
    let account = added["result"]["account"]["id"].as_str().unwrap();
    let watched = (0..100).any(|_| {
        std::thread::sleep(Duration::from_millis(50));
        watch_interest(&ENGINE_OWNED_WATCHES, account, "INBOX")
    });
    FOREGROUND_SESSION.store(false, Ordering::SeqCst);
    forget_deleted_folder_watch(account, "INBOX");
    std::fs::remove_dir_all(&dir).ok();
    assert!(watched);
}

#[test]
fn ffi_init_json_records_mobile_data_dir() {
    let _guard = MOBILE_CONFIG_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let data_dir = CString::new("/tmp/meron-mobile-test").unwrap();
    let raw = unsafe { take_owned_string(meron_core_init_json(data_dir.as_ptr())) };
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(value["ok"], true);
    assert_eq!(value["protocol"], PROTOCOL_VERSION);
    assert_eq!(value["data_dir"], "/tmp/meron-mobile-test");
    assert_eq!(
        *MOBILE_CONFIG.lock().unwrap(),
        Some(MobileConfig {
            data_dir: "/tmp/meron-mobile-test".to_string(),
            db_key: String::new(),
        })
    );
}

#[test]
fn configuring_leaves_the_store_for_the_first_command() {
    let _guard = MOBILE_CONFIG_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = std::env::temp_dir().join(format!("meron-configure-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let data_dir = dir.to_str().unwrap();
    let configured = configure_mobile_core(data_dir, None);
    assert_eq!(configured["ok"], true);
    assert!(!dir.join("meron.db").exists());

    let ping = invoke_mobile_request_json(r#"{"id":1,"method":"ping","params":{}}"#);
    assert_eq!(ping["result"]["pong"], true);
    let status = invoke_mobile_request_json(r#"{"id":2,"method":"core.status","params":{}}"#);
    assert_eq!(status["result"]["migrating"], false);
    assert!(!dir.join("meron.db").exists());

    invoke_mobile_request_json(r#"{"id":3,"method":"account.list","params":{}}"#);
    assert!(dir.join("meron.db").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_malformed_key_is_refused_before_it_is_published() {
    let _guard = MOBILE_CONFIG_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let configured = configure_mobile_core("/tmp/meron-mobile-test", Some("not-a-key"));
    assert!(
        configured["error"]["message"]
            .as_str()
            .unwrap()
            .contains("64 hex")
    );
    assert!(!configured.to_string().contains("not-a-key"));
}

#[test]
fn a_newer_store_waits_for_the_users_choice() {
    let _guard = MOBILE_CONFIG_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = std::env::temp_dir().join(format!("meron-newer-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let data_dir = dir.to_str().unwrap();
    configure_mobile_core(data_dir, None);
    let check =
        || invoke_mobile_request_json(r#"{"id":1,"method":"store.checkNewer","params":{}}"#);
    // No store yet, then a current one: nothing to ask.
    assert!(check()["result"]["newerSchema"].is_null());
    assert!(!dir.join("meron.db").exists(), "the check created nothing");
    invoke_mobile_request_json(r#"{"id":2,"method":"account.list","params":{}}"#);
    assert!(check()["result"]["newerSchema"].is_null());

    let newer = crate::store::check_newer_schema_at(dir.join("meron.db"), None);
    assert_eq!(newer, None);
    {
        let conn = rusqlite::Connection::open(dir.join("meron.db")).unwrap();
        conn.pragma_update(None, "user_version", 9_999).unwrap();
    }
    assert_eq!(check()["result"]["newerSchema"]["found"], 9_999);

    let opened = invoke_mobile_request_json(
        r#"{"id":3,"method":"store.openNewer","params":{"backup":true}}"#,
    );
    let backups = opened["result"]["backups"].as_array().unwrap();
    assert_eq!(backups.len(), 1);
    assert!(Path::new(backups[0].as_str().unwrap()).exists());
    assert!(check()["result"]["newerSchema"].is_null());
    // Another window choosing after this one: the store may be in use by
    // now, so nothing is copied.
    let again = invoke_mobile_request_json(
        r#"{"id":4,"method":"store.openNewer","params":{"backup":true,"found":9999}}"#,
    );
    assert_eq!(again["result"]["backups"].as_array().unwrap().len(), 0);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn ffi_mobile_sync_commands_require_webdav_and_a_foreground_session() {
    struct TestHost;
    impl crate::engine::EngineHost for TestHost {
        fn open_db(&self) -> anyhow::Result<rusqlite::Connection> {
            crate::store::open_at(":memory:")
        }

        fn apply_secret(&self, _: &rusqlite::Connection, _: &str, _: &mut crate::imap::Creds) {}

        fn store_secret(
            &self,
            _: &rusqlite::Connection,
            _: &str,
            _: &crate::secrets::Secrets,
        ) -> anyhow::Result<()> {
            Ok(())
        }
    }
    let engine = Arc::new(Engine::new(Box::new(TestHost)).unwrap());
    let service = {
        let _runtime = engine_runtime().unwrap().enter();
        engine
            .sync_service
            .get_or_init(|| SyncService::start(&engine, Platform::Mobile))
    };
    service.set_foreground(true);
    let call = |method: &str, params: Value| {
        let req = Request {
            id: 7,
            method: method.into(),
            params,
        };
        match dispatch_mobile_sync(Some(&engine), &req) {
            Ok(result) => json!({"result": result}),
            Err(message) => json!({"error": {"message": message}}),
        }
    };
    assert_eq!(call("sync.status", json!({}))["result"]["enabled"], false);
    assert_eq!(
        call("sync.devices", json!({}))["result"],
        json!({"devices": []})
    );
    assert_eq!(
        call("sync.accounts_directory", json!({}))["result"],
        json!({"accounts": []})
    );
    let params = json!({"choices": {"passwords": true, "scope": {
        "all": false, "accounts": ["mobile@example.test"]
    }}});
    let saved = call("sync.set_choices", params.clone());
    assert_eq!(saved["result"]["choices"]["passwords"], true);
    assert_eq!(
        saved["result"]["choices"]["scope"],
        params["choices"]["scope"]
    );
    assert_eq!(call("sync.get_choices", json!({})), saved);
    let enable = call(
        "sync.enable",
        json!({"device_name":"Phone", "folder_path": "/fixture/sync"}),
    );
    assert!(
        enable["error"]["message"]
            .as_str()
            .unwrap()
            .contains("WebDAV")
    );
    let join = call(
        "sync.join",
        json!({
            "device_name": "Phone",
            "payload": {
                "location": {"type": "folder"},
                "group_id": "0123456789abcdef0123456789abcdef",
                "invite_id": "0123456789abcdef0123456789abcdef",
                "secret": "AAAAAAAAAAAAAAAAAAAAAA"
            }
        }),
    );
    assert!(
        join["error"]["message"]
            .as_str()
            .unwrap()
            .contains("folder")
    );
    assert_eq!(call("sync.disable", json!({}))["result"]["enabled"], false);
    service.set_foreground(false);
    let background = call("sync.now", json!({}));
    assert!(
        background["error"]["message"]
            .as_str()
            .unwrap()
            .contains("foreground")
    );
}

#[test]
fn mobile_host_round_trips_device_sync_secrets_without_account_rows() -> anyhow::Result<()> {
    use crate::{engine::EngineHost, secrets::Secrets};

    let db = crate::store::open_at(":memory:")?;
    let host = MobileHost {
        data_dir: String::new(),
    };
    assert!(!host.uses_keychain());
    for id in ["__meron_sync_fixture__", "__meron_sync_webdav_fixture__"] {
        let secret = Secrets {
            password: "fictional sync secret".into(),
            ..Default::default()
        };
        host.store_secret(&db, id, &secret)?;
        assert_eq!(host.load_sync_secret(&db, id)?.password, secret.password);
        host.delete_secret(&db, id)?;
        assert!(host.load_sync_secret(&db, id)?.password.is_empty());
    }
    Ok(())
}

#[test]
fn ffi_init_json_rejects_missing_data_dir() {
    let data_dir = CString::new("  ").unwrap();
    let raw = unsafe { take_owned_string(meron_core_init_json(data_dir.as_ptr())) };
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert!(
        value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("data_dir")
    );
}

#[test]
fn ffi_init_json_handles_null() {
    let raw = unsafe { take_owned_string(meron_core_init_json(ptr::null())) };
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert!(value["error"]["message"].as_str().unwrap().contains("null"));
}

#[test]
fn ffi_free_accepts_null() {
    unsafe { meron_core_string_free(ptr::null_mut()) };
}

#[test]
fn ffi_ready_event_reaches_registered_callback() {
    let _guard = EVENT_CALLBACK_TEST_LOCK.lock().unwrap();
    CAPTURED_EVENTS.lock().unwrap().clear();
    meron_core_register_event_callback(None, ptr::null_mut());
    meron_core_register_event_callback(Some(capture_event), ptr::null_mut());
    assert!(meron_core_emit_ready_event());
    meron_core_register_event_callback(None, ptr::null_mut());

    let events = CAPTURED_EVENTS.lock().unwrap();
    assert_eq!(events.len(), 1);
    let value: serde_json::Value = serde_json::from_str(&events[0]).unwrap();
    assert_eq!(value["event"], "ready");
    assert_eq!(value["detail"]["protocol"], PROTOCOL_VERSION);
}

#[test]
fn ffi_ready_event_reports_false_without_callback() {
    let _guard = EVENT_CALLBACK_TEST_LOCK.lock().unwrap();
    meron_core_register_event_callback(None, ptr::null_mut());
    CAPTURED_EVENTS.lock().unwrap().clear();
    assert!(!meron_core_emit_ready_event());
}

#[test]
fn watch_interest_is_tracked_once_per_folder_and_side() {
    let app: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    let host: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    assert!(set_watch_interest(&app, "acc", "Work", true));
    // Foregrounding again must not double-count the same watch.
    assert!(!set_watch_interest(&app, "acc", "Work", true));
    assert!(set_watch_interest(&host, "acc", "Work", true));

    // The host letting go leaves the open app's interest in place.
    assert!(set_watch_interest(&host, "acc", "Work", false));
    assert!(!watch_interest(&host, "acc", "Work"));
    assert!(watch_interest(&app, "acc", "Work"));
    assert!(!watch_interest(&app, "acc", "Other"));
    assert!(set_watch_interest(&app, "acc", "Work", false));
    assert!(!set_watch_interest(&app, "acc", "Work", false));
}
