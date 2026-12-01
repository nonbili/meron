use std::sync::Arc;

use anyhow::Result;
use meron_core::{
    engine::Engine,
    protocol::Request,
    sync::{Platform, SyncService, dispatch_command},
};
use serde_json::Value;

use crate::{Writer, emit};

pub(crate) fn start(engine: &Arc<Engine>, out: &Writer) {
    let service = engine
        .sync_service
        .get_or_init(|| SyncService::start(engine, Platform::Desktop));
    let mut status = service.subscribe();
    let out = out.clone();
    tokio::spawn(async move {
        while status.changed().await.is_ok() {
            let value = status.borrow_and_update().clone();
            if let Ok(detail) = serde_json::to_value(value) {
                emit(&out, "sync.status", detail).await;
            }
        }
    });
}

pub(crate) async fn dispatch(engine: &Arc<Engine>, req: &Request) -> Result<Value> {
    let service = engine
        .sync_service
        .get_or_init(|| SyncService::start(engine, Platform::Desktop));
    dispatch_command(service, Platform::Desktop, &req.method, &req.params).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use meron_core::{engine::EngineHost, imap, secrets::Secrets, store};
    use rusqlite::Connection;
    use serde_json::json;

    struct Host;

    impl EngineHost for Host {
        fn open_db(&self) -> Result<Connection> {
            store::open_at(":memory:")
        }

        fn apply_secret(&self, _: &Connection, _: &str, _: &mut imap::Creds) {}

        fn store_secret(&self, _: &Connection, _: &str, _: &Secrets) -> Result<()> {
            Ok(())
        }
    }

    async fn call(engine: &Arc<Engine>, method: &str, params: Value) -> Result<Value> {
        dispatch(
            engine,
            &Request {
                id: 1,
                method: method.into(),
                params,
            },
        )
        .await
    }

    #[tokio::test]
    async fn sync_dispatch_exposes_status_choices_and_lists() -> Result<()> {
        let engine = Arc::new(Engine::new(Box::new(Host))?);
        assert_eq!(
            call(&engine, "sync.status", json!({})).await?["enabled"],
            false
        );
        assert_eq!(
            call(&engine, "sync.devices", json!({})).await?,
            json!({"devices":[]})
        );
        assert_eq!(
            call(&engine, "sync.accounts_directory", json!({})).await?,
            json!({"accounts":[]})
        );
        let configured = call(&engine, "sync.set_choices", json!({
            "choices": {"passwords": true, "scope": {"all": false, "accounts": ["fixture@example.test"]}},
            "forwarding_device": null
        })).await?;
        assert_eq!(configured["choices"]["passwords"], true);
        assert_eq!(
            configured["choices"]["scope"],
            json!({"all":false,"accounts":["fixture@example.test"]})
        );
        assert!(configured["forwarding_device"].is_null());
        assert_eq!(
            call(&engine, "sync.get_choices", json!({})).await?,
            configured
        );
        assert!(
            call(&engine, "sync.join", json!({"join_code":"invalid"}))
                .await
                .is_err()
        );
        Ok(())
    }
}
