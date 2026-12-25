//! What signing in left behind: the key to each of Telegram's servers, which
//! one the account lives on, who the account is, and the access hashes that
//! let it address people and channels.

use anyhow::{Context, Result};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use futures::future::BoxFuture;
use grammers_session::types::{DcOption, PeerId, PeerInfo, UpdateState, UpdatesState};
use grammers_session::{Session, SessionData};
use grammers_tl_types as tl;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{SocketAddrV4, SocketAddrV6};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::chat::store::{ChatStore, PrivateWrite};

pub(super) const AUTH: &str = "auth";
const HOME: &str = "home";
pub(super) const SELF: &str = "self";
const PEERS: &str = "peers";

/// Telegram's servers for testing. Those for everybody come with grammers.
const TEST_SERVERS: [(i32, [u8; 4], [u16; 8]); 3] = [
    (
        1,
        [149, 154, 175, 10],
        [0x2001, 0xb28, 0xf23d, 0xf001, 0, 0, 0, 0xe],
    ),
    (
        2,
        [149, 154, 167, 40],
        [0x2001, 0x67c, 0x4e8, 0xf002, 0, 0, 0, 0xe],
    ),
    (
        3,
        [149, 154, 175, 117],
        [0x2001, 0xb28, 0xf23d, 0xf003, 0, 0, 0, 0xe],
    ),
];

#[derive(Debug)]
pub(super) struct SessionError(String);

impl std::error::Error for SessionError {}

impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Telegram session: {}", self.0)
    }
}

impl From<anyhow::Error> for SessionError {
    fn from(err: anyhow::Error) -> Self {
        Self(format!("{err:#}"))
    }
}

/// A server as stored. No `Debug`: the key is the account.
#[derive(Serialize, Deserialize)]
struct StoredServer {
    ipv4: SocketAddrV4,
    ipv6: SocketAddrV6,
    key: Option<String>,
}

/// grammers' view of the store. Update state isn't kept here: it belongs to
/// the checkpoint, stored together with what it covers.
pub(super) struct StoreSession {
    store: Arc<ChatStore>,
    data: Mutex<SessionData>,
}

impl StoreSession {
    pub fn load(store: Arc<ChatStore>, test_servers: bool) -> Result<Self> {
        let mut data = SessionData::default();
        if test_servers {
            data.dc_options = TEST_SERVERS
                .iter()
                .map(|(id, ipv4, ipv6)| {
                    let option = DcOption {
                        id: *id,
                        ipv4: SocketAddrV4::new((*ipv4).into(), 443),
                        ipv6: SocketAddrV6::new((*ipv6).into(), 443, 0, 0),
                        auth_key: None,
                    };
                    (*id, option)
                })
                .collect();
        }
        if let Some(home) = store.private(AUTH, HOME)? {
            data.home_dc = String::from_utf8(home)?.parse()?;
        }
        for (key, value) in store.private_all(AUTH)? {
            let Some(id) = key.strip_prefix("server/") else {
                continue;
            };
            let id = id.parse()?;
            let server: StoredServer =
                serde_json::from_slice(&value).context("read a stored Telegram server")?;
            let auth_key = server
                .key
                .map(|key| {
                    BASE64_STANDARD
                        .decode(key)
                        .ok()
                        .and_then(|key| <[u8; 256]>::try_from(key).ok())
                        .context("a stored Telegram key is damaged")
                })
                .transpose()?;
            data.dc_options.insert(
                id,
                DcOption {
                    id,
                    ipv4: server.ipv4,
                    ipv6: server.ipv6,
                    auth_key,
                },
            );
        }
        Ok(Self {
            store,
            data: Mutex::new(data),
        })
    }

    fn data(&self) -> MutexGuard<'_, SessionData> {
        self.data.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn write(&self, key: String, value: Vec<u8>) -> Result<(), SessionError> {
        Ok(self.store.write_private(&[PrivateWrite {
            space: AUTH.into(),
            key,
            value: Some(value),
        }])?)
    }
}

impl Session for StoreSession {
    type Error = SessionError;

    fn home_dc_id(&self) -> Result<i32, SessionError> {
        Ok(self.data().home_dc)
    }

    fn set_home_dc_id(&self, dc_id: i32) -> BoxFuture<'_, Result<(), SessionError>> {
        Box::pin(async move {
            self.write(HOME.into(), dc_id.to_string().into_bytes())?;
            self.data().home_dc = dc_id;
            Ok(())
        })
    }

    fn dc_option(&self, dc_id: i32) -> Result<Option<DcOption>, SessionError> {
        Ok(self.data().dc_options.get(&dc_id).cloned())
    }

    fn set_dc_option(&self, option: &DcOption) -> BoxFuture<'_, Result<(), SessionError>> {
        let option = option.clone();
        Box::pin(async move {
            let server = StoredServer {
                ipv4: option.ipv4,
                ipv6: option.ipv6,
                key: option.auth_key.map(|key| BASE64_STANDARD.encode(key)),
            };
            let value = serde_json::to_vec(&server).map_err(anyhow::Error::from)?;
            self.write(format!("server/{}", option.id), value)?;
            self.data().dc_options.insert(option.id, option);
            Ok(())
        })
    }

    // Only grammers' own client and update loop use the rest.

    fn peer(&self, _: PeerId) -> BoxFuture<'_, Result<Option<PeerInfo>, SessionError>> {
        Box::pin(async { Ok(None) })
    }

    fn cache_peer(&self, _: PeerInfo) -> BoxFuture<'_, Result<(), SessionError>> {
        Box::pin(async { Ok(()) })
    }

    fn updates_state(&self) -> BoxFuture<'_, Result<UpdatesState, SessionError>> {
        Box::pin(async { Ok(UpdatesState::default()) })
    }

    fn set_update_state(&self, _: UpdateState) -> BoxFuture<'_, Result<(), SessionError>> {
        Box::pin(async { Ok(()) })
    }
}

pub(super) fn self_id(store: &ChatStore) -> Result<Option<i64>> {
    store
        .private(AUTH, SELF)?
        .map(|id| Ok(String::from_utf8(id)?.parse()?))
        .transpose()
}

pub(super) fn set_self_id(store: &ChatStore, id: i64) -> Result<()> {
    store.write_private(&[PrivateWrite {
        space: AUTH.into(),
        key: SELF.into(),
        value: Some(id.to_string().into_bytes()),
    }])
}

/// Access hashes by conversation id (see `convert`).
pub(super) struct Peers(
    Mutex<HashMap<String, AccessHash>>,
    /// When groups and channels were left from here.
    Mutex<HashMap<String, Instant>>,
);

/// For how long what Telegram says can be from before one was left.
const LEFT_FOR: Duration = Duration::from_secs(60);

struct AccessHash {
    hash: i64,
    /// Whether the store has it too. The batch that carries it can fail.
    stored: bool,
}

impl Peers {
    pub fn load(store: &ChatStore) -> Result<Self> {
        let mut peers = HashMap::new();
        for (key, value) in store.private_all(PEERS)? {
            let hash = <[u8; 8]>::try_from(value)
                .ok()
                .context("a stored Telegram access hash is damaged")?;
            let hash = AccessHash {
                hash: i64::from_le_bytes(hash),
                stored: true,
            };
            peers.insert(key, hash);
        }
        Ok(Self(Mutex::new(peers), Mutex::default()))
    }

    fn left(&self) -> MutexGuard<'_, HashMap<String, Instant>> {
        self.1.lock().unwrap_or_else(|err| err.into_inner())
    }

    /// Being left: whatever says otherwise is out of date.
    pub fn leave(&self, conversation: &str) {
        self.left().insert(conversation.into(), Instant::now());
    }

    /// It wasn't left after all.
    pub fn stay(&self, conversation: &str) {
        self.left().remove(conversation);
    }

    /// Any of them may be joined again.
    pub fn forget_left(&self) {
        self.left().clear();
    }

    pub fn just_left(&self, conversation: &str) -> bool {
        let left = self.left();
        left.get(conversation)
            .is_some_and(|at| at.elapsed() < LEFT_FOR)
    }

    fn map(&self) -> MutexGuard<'_, HashMap<String, AccessHash>> {
        self.0.lock().unwrap_or_else(|err| err.into_inner())
    }

    pub fn hash(&self, key: &str) -> Option<i64> {
        self.map().get(key).map(|known| known.hash)
    }

    /// Remember a hash, returning what to store unless the store has it.
    /// Report back with [`Peers::stored`].
    pub fn learn(&self, key: &str, hash: i64) -> Option<PrivateWrite> {
        let mut map = self.map();
        if map
            .get(key)
            .is_some_and(|known| known.stored && known.hash == hash)
        {
            return None;
        }
        let stored = false;
        map.insert(key.to_string(), AccessHash { hash, stored });
        Some(PrivateWrite {
            space: PEERS.into(),
            key: key.into(),
            value: Some(hash.to_le_bytes().to_vec()),
        })
    }

    /// These writes were committed.
    pub fn stored(&self, writes: &[PrivateWrite]) {
        let mut map = self.map();
        for write in writes.iter().filter(|write| write.space == PEERS) {
            if let Some(known) = map.get_mut(&write.key)
                && write.value.as_deref() == Some(&known.hash.to_le_bytes())
            {
                known.stored = true;
            }
        }
    }

    /// How to address a conversation. `None` when its access hash was never
    /// seen.
    pub fn input_peer(&self, conversation: &str) -> Option<tl::enums::InputPeer> {
        let (kind, id) = conversation.split_at_checked(1)?;
        let id: i64 = id.parse().ok()?;
        Some(match kind {
            "g" => tl::types::InputPeerChat { chat_id: id }.into(),
            "u" => tl::types::InputPeerUser {
                user_id: id,
                access_hash: self.hash(conversation)?,
            }
            .into(),
            "c" => tl::types::InputPeerChannel {
                channel_id: id,
                access_hash: self.hash(conversation)?,
            }
            .into(),
            _ => return None,
        })
    }

    pub fn input_channel(&self, channel_id: i64) -> Option<tl::enums::InputChannel> {
        Some(
            tl::types::InputChannel {
                channel_id,
                access_hash: self.hash(&format!("c{channel_id}"))?,
            }
            .into(),
        )
    }
}
