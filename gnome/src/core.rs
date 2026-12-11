//! A client for the meron-core process, speaking the same line-delimited JSON
//! protocol as the desktop app (see meron-core/src/main.rs):
//!
//!   request:  {"id":<u64>,"method":<str>,"params":<json>}
//!   response: {"id":<u64>,"result":<json>} or {"id":<u64>,"error":{"message":<str>}}
//!   event:    {"event":<str>,"detail":<json>}
//!
//! Calls are async so the GTK main loop never waits on the core: a reader
//! thread hands each response to the call that is awaiting it.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

type Pending = Arc<Mutex<HashMap<u64, async_channel::Sender<Result<Value, String>>>>>;

pub struct Core {
    /// The profile the core works on, for the files it keeps beside it.
    pub profile: Profile,
    /// What the core announces on its own, as (event, detail).
    pub events: async_channel::Receiver<(String, Value)>,
    child: Mutex<Child>,
    stdin: Mutex<ChildStdin>,
    next_id: AtomicU64,
    pending: Pending,
}

impl Core {
    /// Start the core on the given profile. Uses `MERON_CORE_BIN` when set,
    /// else the debug build next to this crate.
    pub fn start(profile: Profile) -> std::io::Result<Arc<Core>> {
        let bin = std::env::var_os("MERON_CORE_BIN")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../meron-core/target/debug/meron-core")
            });
        let mut child = Command::new(bin)
            .env("MERON_CORE_DB", &profile.db)
            .env("MERON_MEDIA_DIR", &profile.media)
            .env("MERON_SECURE_MEDIA_DIR", &profile.secure_media)
            // How another Meron app names this one while it has the mail open.
            .env("MERON_APP_NAME", crate::APP_NAME)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let pending: Pending = Arc::default();

        let reader_pending = pending.clone();
        let (announce, events) = async_channel::unbounded();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let Ok(message) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                let Some(id) = message.get("id").and_then(Value::as_u64) else {
                    if let Some(event) = message.get("event").and_then(Value::as_str) {
                        let detail = message.get("detail").cloned().unwrap_or(Value::Null);
                        let _ = announce.send_blocking((event.to_string(), detail));
                    }
                    continue;
                };
                let Some(reply) = reader_pending.lock().unwrap().remove(&id) else {
                    continue;
                };
                let outcome = match message.get("error") {
                    Some(error) => Err(error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("core error")
                        .to_string()),
                    None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                };
                let _ = reply.send_blocking(outcome);
            }
            // The core is gone: fail whatever is still waiting.
            for (_, reply) in reader_pending.lock().unwrap().drain() {
                let _ = reply.send_blocking(Err("the core stopped".into()));
            }
        });

        Ok(Arc::new(Core {
            profile,
            events,
            child: Mutex::new(child),
            stdin: Mutex::new(stdin),
            next_id: AtomicU64::new(1),
            pending,
        }))
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (reply, response) = async_channel::bounded(1);
        self.pending.lock().unwrap().insert(id, reply);
        let line = json!({ "id": id, "method": method, "params": params }).to_string();
        {
            let mut stdin = self.stdin.lock().unwrap();
            if let Err(err) = writeln!(stdin, "{line}").and_then(|_| stdin.flush()) {
                self.pending.lock().unwrap().remove(&id);
                return Err(err.to_string());
            }
        }
        response
            .recv()
            .await
            .map_err(|_| "the core stopped".to_string())?
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.child.lock().unwrap().kill();
    }
}

/// Where a Meron profile keeps its data: the same folders as the desktop app,
/// so both share the accounts (one at a time, as the core's lock sees to).
pub struct Profile {
    db: PathBuf,
    media: PathBuf,
    secure_media: PathBuf,
    /// What the user picked rather than received (account photos, chat
    /// wallpapers, files attached to mail being written): kept beside the
    /// database, out of the cache, as the desktop app keeps them.
    user_media: PathBuf,
    /// The GNOME app's window size (see window_state.rs), apart from the
    /// desktop app's window.json, which shares the folder.
    pub window_state: PathBuf,
}

/// The `/media/<kind>/…` files kept in `user_media`.
const USER_MEDIA_KINDS: [&str; 3] = ["avatars", "wallpapers", "outgoing"];

impl Profile {
    pub fn named(name: &str) -> Profile {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or(home.join(".config"));
        let cache = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .unwrap_or(home.join(".cache"));
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or(cache.clone());
        Profile {
            user_media: config.join(name).join("media"),
            window_state: config.join(name).join("gnome-window.json"),
            db: config.join(name).join("meron.db"),
            media: cache.join(name).join("attachments"),
            secure_media: runtime.join(name).join("secure-media"),
        }
    }

    /// The file the core wrote for an attachment key (served as /media/<key>
    /// in the desktop app). Keys come from mail, so only plain names inside
    /// the media folders are taken: nothing absolute, nothing with "..".
    pub fn media_file(&self, key: &str) -> Option<PathBuf> {
        // Decrypted mail's files live in the secure folder, which is wiped.
        let kind = key.split('/').next().unwrap_or_default();
        let (root, rest) = match key.strip_prefix("e2ee/") {
            Some(rest) => (&self.secure_media, rest),
            None if USER_MEDIA_KINDS.contains(&kind) => (&self.user_media, key),
            None => (&self.media, key),
        };
        let rest = Path::new(rest);
        let plain = rest
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        (plain && !rest.as_os_str().is_empty()).then(|| root.join(rest))
    }
}

impl Profile {
    /// Keeps an account's photo as the desktop app does, and returns the
    /// address the account refers to it by.
    pub fn keep_avatar(&self, account: &str, bytes: &[u8], ext: &str) -> std::io::Result<String> {
        let folder: String = account
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let name = format!("{}.{ext}", gtk::glib::uuid_string_random());
        let dir = self.user_media.join("avatars").join(&folder);
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(&name), bytes)?;
        Ok(format!("/media/avatars/{folder}/{name}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_file_stays_inside_media_folders() {
        let profile = Profile {
            db: "/config/meron.db".into(),
            media: "/cache/attachments".into(),
            secure_media: "/run/secure-media".into(),
            user_media: "/config/media".into(),
            window_state: "/config/gnome-window.json".into(),
        };
        assert_eq!(
            profile.media_file("avatars/ann-x-com/a.png"),
            Some("/config/media/avatars/ann-x-com/a.png".into())
        );
        assert_eq!(
            profile.media_file("acc/INBOX/1/0.txt"),
            Some("/cache/attachments/acc/INBOX/1/0.txt".into())
        );
        assert_eq!(
            profile.media_file("e2ee/acc/INBOX/1/0.txt"),
            Some("/run/secure-media/acc/INBOX/1/0.txt".into())
        );
        for key in [
            "",
            "e2ee/",
            "/etc/passwd",
            "../meron.db",
            "acc/../../x",
            "e2ee/../x",
            "./x",
        ] {
            assert_eq!(profile.media_file(key), None, "{key}");
        }
    }
}
