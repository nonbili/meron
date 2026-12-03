use std::path::PathBuf;

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;

use super::{
    Choices, InvitePayload, Platform, StoreLocation, SyncCommand, SyncService, SyncTarget,
    WebDavCredentials,
};

pub async fn dispatch_command(
    service: &SyncService,
    platform: Platform,
    method: &str,
    p: &Value,
) -> Result<Value> {
    let command = match method {
        "sync.status" => return Ok(serde_json::to_value(service.status())?),
        "sync.enable" => SyncCommand::Enable {
            target: target(p, platform)?.context("provide a sync folder or WebDAV credentials")?,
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
            ensure!(
                platform != Platform::Mobile || !matches!(payload.location, StoreLocation::Folder),
                "This join code requires a sync folder"
            );
            SyncCommand::Join {
                target: target(p, platform)?,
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
        "sync.set_webdav_proxy" => SyncCommand::SetWebDavProxy {
            proxy: serde_json::from_value(p.get("proxy").context("missing proxy")?.clone())
                .map_err(|_| anyhow::anyhow!("invalid WebDAV proxy choice"))?,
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

fn target(params: &Value, platform: Platform) -> Result<Option<SyncTarget>> {
    ensure!(
        platform != Platform::Mobile || params.get("folder_path").is_none(),
        "Device sync on mobile requires WebDAV"
    );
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

fn req_str(params: &Value, key: &str) -> Result<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .with_context(|| format!("missing string param: {key}"))
}
