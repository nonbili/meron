//! Calling Telegram's methods.

use async_trait::async_trait;
use grammers_mtsender::{InvocationError, SenderPoolHandle};
use grammers_session::Session;
use grammers_tl_types::{Deserializable, RemoteCall};
use std::sync::Arc;
use std::time::Duration;

use super::session::StoreSession;

/// Waits longer than this are for the caller to deal with.
const LONGEST_FLOOD_WAIT: u32 = 60;

#[async_trait]
pub(super) trait Rpc: Send + Sync {
    /// Send a serialized request to the account's server.
    async fn invoke(&self, body: Vec<u8>) -> Result<Vec<u8>, InvocationError>;

    /// The account lives on another server: use that one from now on.
    async fn move_to(&self, dc_id: i32) -> Result<(), InvocationError>;
}

pub(super) struct Network {
    pub handle: SenderPoolHandle,
    pub session: Arc<StoreSession>,
}

fn session_error(err: impl std::error::Error + Send + Sync + 'static) -> InvocationError {
    InvocationError::Session(Box::new(err))
}

#[async_trait]
impl Rpc for Network {
    async fn invoke(&self, body: Vec<u8>) -> Result<Vec<u8>, InvocationError> {
        let dc_id = self.session.home_dc_id().map_err(session_error)?;
        self.handle.raw_invoke_in_dc(dc_id, body).await
    }

    async fn move_to(&self, dc_id: i32) -> Result<(), InvocationError> {
        let old = self.session.home_dc_id().map_err(session_error)?;
        self.session
            .set_home_dc_id(dc_id)
            .await
            .map_err(session_error)?;
        if old != dc_id {
            self.handle.disconnect_from_dc(old);
        }
        Ok(())
    }
}

/// Call a method once.
pub(super) async fn call<R: RemoteCall>(
    rpc: &dyn Rpc,
    request: &R,
) -> Result<R::Return, InvocationError> {
    let body = rpc.invoke(request.to_bytes()).await?;
    Ok(R::Return::from_bytes(&body)?)
}

/// Whether the server, rather than the request, is at fault. Timeouts have
/// negative codes.
pub(super) fn is_server_trouble(err: &InvocationError) -> bool {
    matches!(err, InvocationError::Rpc(rpc) if rpc.code >= 500 || rpc.code < 0)
}

/// Call a method that only reads, so it can wait and be repeated: when asked
/// to slow down, for a server's hiccup, and once for a dropped connection.
pub(super) async fn fetch<R: RemoteCall>(
    rpc: &dyn Rpc,
    request: &R,
) -> Result<R::Return, InvocationError> {
    let mut tries = 0;
    loop {
        let err = match call(rpc, request).await {
            Ok(answer) => return Ok(answer),
            Err(err) => err,
        };
        tries += 1;
        let wait = match &err {
            InvocationError::Rpc(rpc_err) if rpc_err.code == 420 => match rpc_err.value {
                Some(seconds) if seconds <= LONGEST_FLOOD_WAIT && tries <= 3 => {
                    Duration::from_secs(seconds.into())
                }
                _ => return Err(err),
            },
            InvocationError::Io(_) if tries == 1 => Duration::from_secs(1),
            err if is_server_trouble(err) && tries <= 2 => Duration::from_secs(tries),
            _ => return Err(err),
        };
        tokio::time::sleep(wait).await;
    }
}
