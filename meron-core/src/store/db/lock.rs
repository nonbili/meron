//! One Meron app per profile at a time. The desktop app and the GNOME
//! front-end can share a profile, but two cores working on the same store at
//! once would each sync, prune and migrate it behind the other's back. A
//! second app waits until the first one closes, then carries on.

use anyhow::{Context, Result};
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};

/// The app this core works for, as people know it ("Meron", "Meron for
/// GNOME"), told by the app through `MERON_APP_NAME`.
fn app_name() -> String {
    std::env::var("MERON_APP_NAME")
        .ok()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Meron".to_string())
}

/// Held for as long as the core uses the profile's store. The operating system
/// lets go of it when the process ends, however it ends.
#[derive(Debug)]
pub struct StoreLock {
    _file: File,
}

/// The store is in use by another app: [`StoreInUse::wait`] takes the lock
/// once that app has closed.
#[derive(Debug)]
pub struct StoreInUse {
    file: File,
    by: Option<String>,
}

impl StoreInUse {
    /// The app that has the store open, when it said.
    pub fn by(&self) -> Option<&str> {
        self.by.as_deref()
    }

    /// Wait until the other app closes, then lock the store. Blocks.
    pub fn wait(self) -> Result<StoreLock> {
        self.file.lock().context("wait for the store lock")?;
        claim(self.file)
    }
}

pub enum LockAttempt {
    Locked(StoreLock),
    InUse(StoreInUse),
}

/// Lock the profile's store, or find out who has it.
pub fn lock_store() -> Result<LockAttempt> {
    lock_store_at(super::open::db_path())
}

pub fn lock_store_at(db: impl AsRef<Path>) -> Result<LockAttempt> {
    let path = lock_path(db.as_ref());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&path)
        .with_context(|| format!("open {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => claim(file).map(LockAttempt::Locked),
        Err(TryLockError::WouldBlock) => {
            // Where the lock keeps others from reading (Windows), the name
            // stays unknown.
            let mut by = String::new();
            let _ = file.read_to_string(&mut by);
            let by = Some(by.trim().to_string()).filter(|by| !by.is_empty());
            Ok(LockAttempt::InUse(StoreInUse { file, by }))
        }
        // A file system without locks shouldn't keep Meron from starting.
        Err(TryLockError::Error(err)) => {
            crate::mlog!(
                crate::log::Level::Warn,
                "store",
                "can't lock {}: {err}; not guarding against a second app",
                path.display()
            );
            Ok(LockAttempt::Locked(StoreLock { _file: file }))
        }
    }
}

/// Note in the locked file which app has the store, for the next one to say.
fn claim(mut file: File) -> Result<StoreLock> {
    file.set_len(0)?;
    file.rewind()?;
    file.write_all(app_name().as_bytes())?;
    file.flush()?;
    Ok(StoreLock { _file: file })
}

/// Where the app holding the store listens for another Meron app asking it
/// to quit, so that one can go ahead.
pub fn quit_socket_path() -> PathBuf {
    beside(&super::open::db_path(), ".sock")
}

/// Next to the store, like SQLite's own `-wal` and `-shm` files.
fn lock_path(db: &Path) -> PathBuf {
    beside(db, ".lock")
}

fn beside(db: &Path, suffix: &str) -> PathBuf {
    let mut name = db.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn locked(attempt: LockAttempt) -> StoreLock {
        match attempt {
            LockAttempt::Locked(lock) => lock,
            LockAttempt::InUse(_) => panic!("expected the lock"),
        }
    }

    #[test]
    fn second_app_learns_who_has_the_store_and_gets_it_once_released() {
        let dir = std::env::temp_dir().join(format!("meron-lock-test-{}", uuid::Uuid::new_v4()));
        let db = dir.join("meron.db");
        let first = locked(lock_store_at(&db).unwrap());
        let LockAttempt::InUse(waiting) = lock_store_at(&db).unwrap() else {
            panic!("second lock should find the store in use");
        };
        #[cfg(unix)]
        assert_eq!(waiting.by(), Some("Meron"));
        // Another profile is not affected.
        let other = locked(lock_store_at(dir.join("other.db")).unwrap());

        let waiter = std::thread::spawn(move || waiting.wait());
        drop(first);
        let second = waiter
            .join()
            .unwrap()
            .expect("lock once the first app closed");
        let LockAttempt::InUse(_) = lock_store_at(&db).unwrap() else {
            panic!("the waiting app should hold the store now");
        };
        drop((second, other));
        let _ = std::fs::remove_dir_all(dir);
    }
}
