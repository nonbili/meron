use std::{path::PathBuf, sync::Arc};

use anyhow::{Context, Result, bail, ensure};
use meron_core::{
    engine::Engine,
    protocol::Request,
    sync::{
        Choices, InvitePayload, Platform, SyncCommand, SyncService, SyncTarget, WebDavCredentials,
    },
};
use serde_json::Value;

use crate::{Writer, emit, sidecar::params::req_str};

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
    let p = &req.params;
    let service = engine
        .sync_service
        .get_or_init(|| SyncService::start(engine, Platform::Desktop));
    let command = match req.method.as_str() {
        "sync.status" => return Ok(serde_json::to_value(service.status())?),
        "sync.enable" => SyncCommand::Enable {
            target: target(p)?.context("provide a sync folder or WebDAV credentials")?,
            device_name: req_str(p, "device_name")?,
        },
        "sync.disable" => SyncCommand::Disable,
        "sync.join" => {
            ensure!(
                p.get("payload").is_some() ^ p.get("join_code").is_some(),
                "provide one sync join code or QR payload"
            );
            let payload = if let Some(payload) = p.get("payload") {
                serde_json::from_value::<InvitePayload>(payload.clone())
                    .map_err(|_| anyhow::anyhow!("invalid sync QR payload"))?
            } else {
                InvitePayload::parse(&req_str(p, "join_code")?)?
            };
            SyncCommand::Join {
                target: target(p)?,
                device_name: req_str(p, "device_name")?,
                payload,
            }
        }
        "sync.invite" => SyncCommand::Invite {
            include_password: p
                .get("include_password")
                .map(|value| value.as_bool().context("invalid include_password"))
                .transpose()?
                .unwrap_or(false),
        },
        "sync.update_webdav_password" => SyncCommand::UpdateWebDavPassword {
            password: req_str(p, "password")?,
        },
        "sync.devices" => SyncCommand::Devices,
        "sync.remove_device" => SyncCommand::RemoveDevice {
            device_id: req_str(p, "device_id")?,
        },
        "sync.get_choices" => SyncCommand::GetChoices,
        "sync.set_choices" => SyncCommand::SetChoices {
            choices: serde_json::from_value::<Choices>(
                p.get("choices").context("missing sync choices")?.clone(),
            )?,
            forwarding_device: p
                .get("forwarding_device")
                .cloned()
                .map(serde_json::from_value)
                .transpose()?,
        },
        "sync.accounts_directory" => SyncCommand::AccountsDirectory,
        "sync.now" => SyncCommand::Now,
        method => bail!("unknown method {method}"),
    };
    Ok(serde_json::to_value(service.request(command).await?)?)
}

fn target(params: &Value) -> Result<Option<SyncTarget>> {
    match (params.get("folder_path"), params.get("webdav")) {
        (Some(_), Some(_)) => bail!("provide one sync folder or WebDAV setup"),
        (Some(_), None) => Ok(Some(SyncTarget::Folder(PathBuf::from(req_str(
            params,
            "folder_path",
        )?)))),
        (None, Some(webdav)) => {
            let credentials = serde_json::from_value::<WebDavCredentials>(webdav.clone())
                .map_err(|_| anyhow::anyhow!("invalid WebDAV credentials"))?;
            Ok(Some(SyncTarget::Webdav(credentials)))
        }
        (None, None) => Ok(None),
    }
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
