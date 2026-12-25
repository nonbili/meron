//! Which chat accounts exist. Each is a directory, `chat/<account id>/`,
//! holding `chat.db` and whatever files its service's library keeps. The
//! directory is the record: there is no list elsewhere to fall out of step.

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::store::ChatStore;
use crate::log::Level;

const SERVICE: &str = "service";
const DATABASE: &str = "chat.db";
/// Ends the name of a directory being removed.
const REMOVING: &str = ".removing";

/// The accounts of one profile.
#[derive(Clone)]
pub struct Accounts {
    root: PathBuf,
    key: String,
    late_news: bool,
}

impl Accounts {
    /// This profile's accounts. Fails when Meron runs without a store key:
    /// chat never keeps login keys unencrypted.
    pub fn open_profile() -> Result<Self> {
        let key = crate::store::store_key()?
            .context("chat needs an encrypted store, and the keychain is turned off")?;
        Self::open(crate::store::app_dir().join("chat"), key)
    }

    /// The accounts under `root`, finishing any removal a crash cut short.
    /// What still can't be removed is left for the next time.
    pub fn open(root: PathBuf, key: String) -> Result<Self> {
        let accounts = Self {
            root,
            key,
            late_news: false,
        };
        if accounts.root.exists() {
            accounts.keep_private()?;
        }
        for name in accounts.directories()? {
            if name.ends_with(REMOVING)
                && let Err(err) = std::fs::remove_dir_all(accounts.root.join(&name))
            {
                crate::mlog!(Level::Warn, "chat", "finish removing {name}: {err:#}");
            }
        }
        Ok(accounts)
    }

    /// As those of an app that only looks for messages now and then, see
    /// [`ChatStore::announce_late`].
    pub fn with_late_news(self) -> Self {
        Self {
            late_news: true,
            ..self
        }
    }

    fn open_store(&self, path: &Path) -> Result<ChatStore> {
        let store = ChatStore::open(path, &self.key)?;
        if self.late_news {
            store.announce_late()?;
        }
        Ok(store)
    }

    fn directories(&self) -> Result<Vec<String>> {
        let entries = match std::fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => {
                return Err(err).with_context(|| format!("read {}", self.root.display()));
            }
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry?;
            if entry.file_type()?.is_dir()
                && let Ok(name) = entry.file_name().into_string()
            {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    pub fn list(&self) -> Result<Vec<String>> {
        let mut ids = self.directories()?;
        ids.retain(|id| is_account_id(id) && self.root.join(id).join(DATABASE).exists());
        Ok(ids)
    }

    /// Attachments aren't encrypted, so nobody else on this computer may look
    /// into the directory.
    fn keep_private(&self) -> Result<()> {
        std::fs::create_dir_all(&self.root)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // A server's sandbox lets nobody change permissions: there the
            // folder comes with these.
            let mode = std::fs::metadata(&self.root)?.permissions().mode();
            if mode & 0o777 == 0o700 {
                return Ok(());
            }
            let only_me = std::fs::Permissions::from_mode(0o700);
            std::fs::set_permissions(&self.root, only_me)
                .with_context(|| format!("protect {}", self.root.display()))?;
        }
        Ok(())
    }

    pub fn create(&self, service: &str) -> Result<(String, Arc<ChatStore>)> {
        self.keep_private()?;
        let id = uuid::Uuid::new_v4().to_string();
        let store = self.open_store(&self.dir(&id)?.join(DATABASE))?;
        store.set_meta(SERVICE, service)?;
        Ok((id, Arc::new(store)))
    }

    /// Open an account and say which service it is on.
    pub fn open_account(&self, id: &str) -> Result<(String, Arc<ChatStore>)> {
        let path = self.dir(id)?.join(DATABASE);
        if !path.exists() {
            bail!("no chat account {id}");
        }
        let store = self.open_store(&path)?;
        let service = store
            .meta(SERVICE)?
            .with_context(|| format!("chat account {id} doesn't say its service"))?;
        Ok((service, Arc::new(store)))
    }

    /// Where a service's library can keep files of its own.
    pub fn dir(&self, id: &str) -> Result<PathBuf> {
        if !is_account_id(id) {
            bail!("not a chat account id: {id:?}");
        }
        Ok(self.root.join(id))
    }

    /// Remove an account and everything stored for it. Close its store first.
    /// The rename decides it: a crash after that is finished by the next
    /// [`Accounts::open`].
    pub fn remove(&self, id: &str) -> Result<()> {
        let dir = self.dir(id)?;
        let removing = self.root.join(format!("{id}{REMOVING}"));
        std::fs::rename(&dir, &removing).with_context(|| format!("remove chat account {id}"))?;
        sync_dir(&self.root);
        std::fs::remove_dir_all(&removing).with_context(|| format!("remove chat account {id}"))
    }
}

/// Ids become paths, so only what [`Accounts::create`] makes is accepted.
fn is_account_id(id: &str) -> bool {
    uuid::Uuid::try_parse(id).is_ok_and(|uuid| uuid.to_string() == id)
}

fn sync_dir(path: &Path) {
    #[cfg(unix)]
    if let Ok(dir) = std::fs::File::open(path) {
        let _ = dir.sync_all();
    }
    #[cfg(not(unix))]
    let _ = path;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[test]
    fn accounts_are_created_listed_and_removed() {
        let dir = TempDir::new("chat-accounts");
        let accounts = Accounts::open(dir.join("chat"), KEY.into()).unwrap();
        assert!(accounts.list().unwrap().is_empty());
        let (first, store) = accounts.create("fake").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join("chat")).unwrap().permissions();
            assert_eq!(mode.mode() & 0o777, 0o700);
        }
        drop(store);
        let (second, _keep) = accounts.create("fake").unwrap();
        let mut ids = vec![first.clone(), second.clone()];
        ids.sort();
        assert_eq!(accounts.list().unwrap(), ids);
        assert_eq!(accounts.open_account(&first).unwrap().0, "fake");

        accounts.remove(&first).unwrap();
        assert_eq!(accounts.list().unwrap(), [second]);
        assert!(accounts.open_account(&first).is_err());
    }

    #[test]
    fn an_interrupted_removal_is_finished_on_the_next_open() {
        let dir = TempDir::new("chat-accounts");
        let root = dir.join("chat");
        let accounts = Accounts::open(root.clone(), KEY.into()).unwrap();
        let (id, store) = accounts.create("fake").unwrap();
        drop(store);
        let half = root.join(format!("{id}{REMOVING}"));
        std::fs::rename(root.join(&id), &half).unwrap();
        assert!(accounts.list().unwrap().is_empty());

        Accounts::open(root, KEY.into()).unwrap();
        assert!(!half.exists());
    }

    #[test]
    fn an_id_cannot_leave_the_directory() {
        let dir = TempDir::new("chat-accounts");
        let accounts = Accounts::open(dir.join("chat"), KEY.into()).unwrap();
        for id in ["..", "", "../meron.db", "ABC"] {
            assert!(accounts.remove(id).is_err());
            assert!(accounts.open_account(id).is_err());
        }
    }
}
