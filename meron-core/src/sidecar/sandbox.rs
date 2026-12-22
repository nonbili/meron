//! A worker's sandbox (`MERON_WORKER=1`, Linux): before the runtime starts any
//! thread, the worker gives up the files it has no business with, with
//! Landlock. A multi-user server runs one worker per user, each parsing mail
//! strangers sent, as the same system user as the gateway: without this, a
//! worker taken over by a crafted message could read every other user's
//! store and the gateway's master key. With it, the worker writes only its
//! user's profile and cache (its temporary files among them), and reads only
//! those and what the system lends any program: its libraries, and the few
//! files under `/etc` that name lookups, time zones and the dynamic linker
//! read. TLS needs none: the core trusts the roots built into it
//! (webpki-roots). The gateway names what must stay out of reach
//! (`MERON_WORKER_PRIVATE`: the master key, its TLS key, the data and cache
//! folders); a worker whose read rules would cover one of those refuses to
//! start.
//!
//! A second part (sidecar/seccomp.rs) refuses it the system calls to open
//! sockets, start processes and touch other processes: the gateway connects
//! for it (`net_broker`), to the addresses allowed only.
//!
//! `MERON_WORKER_SANDBOX=off` runs without, for a system where it gets in the
//! way. On a kernel without Landlock or such filters the worker runs without
//! them, and says so, unless `MERON_WORKER_SANDBOX=required`.

#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};

/// Whether the sandbox is wanted: on unless `MERON_WORKER_SANDBOX=off`.
pub(crate) fn wanted() -> bool {
    std::env::var_os("MERON_WORKER_SANDBOX").is_none_or(|value| value != "off")
}

/// Whether the worker is to run only fully in its sandbox.
#[cfg(target_os = "linux")]
fn required() -> bool {
    std::env::var_os("MERON_WORKER_SANDBOX").is_some_and(|value| value == "required")
}

/// The gateway's end to ask for connections, if it gave one
/// (`MERON_WORKER_NET`, a descriptor's number).
#[cfg(target_os = "linux")]
pub(crate) fn broker_fd() -> Option<std::os::fd::RawFd> {
    std::env::var("MERON_WORKER_NET").ok()?.parse().ok()
}

/// What the worker may reach: folders and files it reads, and those it also
/// writes. Paths that don't exist are left out.
#[cfg(target_os = "linux")]
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Allowed {
    pub(crate) read: Vec<PathBuf>,
    pub(crate) write: Vec<PathBuf>,
}

/// The worker's folders, from the environment the gateway gave it
/// (server/workers.go workerEnv): its profile (`HOME`) and its cache (the
/// folder of `MERON_MEDIA_DIR`), each created if missing, as the worker would
/// on first use. Not `TMPDIR`, which is inside the cache: a folder the worker
/// may replace (with a link elsewhere, for the next worker to be granted) is
/// never one of its rules.
#[cfg(target_os = "linux")]
pub(crate) fn worker_folders(env: impl Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    if let Some(home) = env("HOME") {
        folders.push(PathBuf::from(home));
    }
    if let Some(cache) =
        env("MERON_MEDIA_DIR").and_then(|media| Path::new(&media).parent().map(Path::to_path_buf))
    {
        folders.push(cache);
    }
    // Relative to the working folder, the gateway's, as the gateway gave
    // them (MERON_SERVER_DATA=./data, say); never the root.
    folders
        .into_iter()
        .filter_map(|folder| std::path::absolute(folder).ok())
        .filter(|folder| folder.parent().is_some())
        .collect()
}

/// The rules for a worker writing `folders`.
#[cfg(target_os = "linux")]
pub(crate) fn allowed(folders: &[PathBuf]) -> Allowed {
    let mut read: Vec<PathBuf> = [
        "/usr",
        "/lib",
        "/lib64",
        "/bin",
        // Of /etc, what name lookups, time zones and the dynamic linker read;
        // not the rest, where a server's own secrets may be (TLS keys in
        // /etc/ssl and /etc/pki among them).
        "/etc/hosts",
        "/etc/resolv.conf",
        "/etc/nsswitch.conf",
        "/etc/host.conf",
        "/etc/gai.conf",
        "/etc/services",
        "/etc/protocols",
        "/etc/localtime",
        "/etc/ld.so.cache",
        // NixOS keeps libraries and the system's files here.
        "/nix/store",
        "/run/current-system",
        "/dev/urandom",
        "/dev/random",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    // /etc/resolv.conf is often a link into /run (systemd-resolved,
    // NetworkManager), whose file is replaced as the network changes: the
    // folder it leads to then, if it is one of those resolvers' own, not
    // all of /run. Anywhere else, the file it leads to alone.
    if let Ok(target) = std::fs::canonicalize("/etc/resolv.conf") {
        const RESOLVER_FOLDERS: [&str; 4] = [
            "/run/systemd/resolve",
            "/run/NetworkManager",
            "/run/resolvconf",
            "/run/connman",
        ];
        match target.parent() {
            Some(folder)
                if RESOLVER_FOLDERS
                    .iter()
                    .any(|known| folder == Path::new(known)) =>
            {
                read.push(folder.to_path_buf())
            }
            _ => read.push(target),
        }
    }
    // The worker's own process files, not every process's.
    if let Ok(own) = std::fs::canonicalize("/proc/self") {
        read.push(own);
    }
    let mut write: Vec<PathBuf> = folders.to_vec();
    write.push(PathBuf::from("/dev/null"));
    // A link in /etc (NixOS's, say) is granted where it leads: reading it
    // reaches that file.
    let mut read: Vec<PathBuf> = read
        .into_iter()
        .filter_map(|path| std::fs::canonicalize(path).ok())
        .collect();
    read.sort();
    read.dedup();
    write.retain(|path| path.exists());
    Allowed { read, write }
}

/// The first of `private` (absolute paths) that one of `read` (canonical
/// paths) would let a worker read, with that rule.
#[cfg(target_os = "linux")]
pub(crate) fn exposed<'a>(read: &'a [PathBuf], private: &[PathBuf]) -> Option<(PathBuf, &'a Path)> {
    private.iter().find_map(|path| {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        read.iter()
            .find(|rule| path.starts_with(rule))
            .map(|rule| (path, rule.as_path()))
    })
}

/// Restricts the calling thread, and every thread and process it starts from
/// now on, to the worker's folders. Call before any other thread exists.
/// Exits on a failure: a worker that asked for a sandbox and can't have one
/// doesn't run without.
#[cfg(target_os = "linux")]
pub(crate) fn restrict_worker() {
    let fail = |message: String| -> ! {
        meron_core::elog!(
            "meron-core: worker sandbox: {message} (MERON_SERVER_WORKER_SANDBOX=off runs workers without)"
        );
        std::process::exit(1);
    };
    // Its memory holds its user's mailbox passwords: no core dump of it, by
    // the kernel or a core handler, and no other process of the server's
    // system user may read it through ptrace or /proc.
    // SAFETY: prctl with integer arguments only.
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
        fail(format!("not dumpable: {}", std::io::Error::last_os_error()));
    }
    match landlock_version() {
        Ok(0) if required() => fail("this kernel has no Landlock".into()),
        Ok(version) if required() && version < REQUIRED_LANDLOCK => fail(format!(
            "this kernel's Landlock (version {version}) lets a worker truncate files outside its folders: Linux 6.2 or later doesn't"
        )),
        Ok(_) => {}
        Err(e) => fail(e),
    }
    let folders = worker_folders(|key| std::env::var(key).ok());
    for folder in &folders {
        use std::os::unix::fs::DirBuilderExt;
        let _ = std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder);
        // Granted is what a link leads to: the gateway makes none.
        if std::fs::symlink_metadata(folder).is_ok_and(|meta| meta.file_type().is_symlink()) {
            fail(format!("{} is a link", folder.display()));
        }
    }
    let allowed = allowed(&folders);
    // As the gateway gave them, one absolute path a line: read as bytes, so
    // no path is lost, and any that isn't absolute stops the worker.
    let private: Vec<PathBuf> = {
        use std::os::unix::ffi::OsStrExt;
        let list = std::env::var_os("MERON_WORKER_PRIVATE").unwrap_or_default();
        list.as_bytes()
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| PathBuf::from(std::ffi::OsStr::from_bytes(line)))
            .collect()
    };
    if let Some(path) = private.iter().find(|path| !path.is_absolute()) {
        fail(format!(
            "MERON_WORKER_PRIVATE: {} is not absolute",
            path.display()
        ));
    }
    // Writing a folder reads it too: a key kept in a user's profile is that
    // worker's to read. The data and cache folders hold the profiles, so
    // only a folder above them, never in one, exposes them.
    let rules: Vec<PathBuf> = allowed
        .read
        .iter()
        .cloned()
        .chain(
            allowed
                .write
                .iter()
                .filter_map(|path| std::fs::canonicalize(path).ok()),
        )
        .collect();
    if let Some((path, rule)) = exposed(&rules, &private) {
        fail(format!(
            "{} is under {}, which workers read: keep the master key and TLS key out of the system's folders and of users' profiles, and the data and cache folders elsewhere",
            path.display(),
            rule.display()
        ));
    }
    match restrict(&allowed) {
        Ok(Enforced::Fully) => {}
        Ok(Enforced::Partly) => meron_core::elog!(
            "meron-core: this kernel's Landlock is older than the sandbox's (Linux 6.10): the worker reads and writes only its folders, but may still truncate files elsewhere (before Linux 6.2) or use devices' ioctls"
        ),
        Ok(Enforced::Not) if required() => fail("this kernel has no Landlock".into()),
        Ok(Enforced::Not) => meron_core::elog!(
            "meron-core: this kernel has no Landlock: the worker runs without its sandbox, able to read what the server's system user can"
        ),
        Err(e) => fail(e.to_string()),
    }
    let brokered = broker_fd().is_some();
    if required() && !brokered {
        fail("the server makes no connections for its workers".into());
    }
    match super::seccomp::restrict(brokered) {
        Ok(()) => {}
        Err(e) if required() => fail(format!("system call filter: {e}")),
        Err(e) => meron_core::elog!(
            "meron-core: no system call filter ({e}): the worker may open connections and reach other processes of the server's system user"
        ),
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn restrict_worker() {}

/// The Landlock a worker needs where the sandbox is required: the first (Linux
/// 6.2) that keeps it from truncating files, other users' stores among them.
/// What later ones add, devices' ioctls, reaches none it could open.
#[cfg(target_os = "linux")]
const REQUIRED_LANDLOCK: i64 = 3;

/// Asks the kernel for Landlock's version. Its absence is 0, so a worker
/// runs on with a warning; a call refused another way (a seccomp filter's
/// EPERM, which the landlock crate takes for absence) is an error, so it
/// doesn't.
#[cfg(target_os = "linux")]
fn landlock_version() -> Result<i64, String> {
    const LANDLOCK_CREATE_RULESET_VERSION: libc::c_uint = 1;
    // SAFETY: the version query takes no ruleset (null, size 0).
    let version = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<libc::c_void>(),
            0usize,
            LANDLOCK_CREATE_RULESET_VERSION,
        )
    };
    if version >= 0 {
        return Ok(version as i64);
    }
    let error = std::io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::ENOSYS | libc::EOPNOTSUPP) => Ok(0),
        _ => Err(format!(
            "Landlock refused: {error} (a seccomp filter? allow landlock_create_ruleset, landlock_add_rule and landlock_restrict_self)"
        )),
    }
}

/// How much of a sandbox the kernel enforces.
#[cfg(target_os = "linux")]
#[derive(Debug, PartialEq)]
pub(crate) enum Enforced {
    Fully,
    /// An older Landlock: reads and writes are kept to the rules, but not
    /// every later right (truncation before Linux 6.2, say).
    Partly,
    /// No Landlock at all.
    Not,
}

/// Applies `allowed`, as fully as the kernel can.
#[cfg(target_os = "linux")]
pub(crate) fn restrict(allowed: &Allowed) -> Result<Enforced, landlock::RulesetError> {
    use landlock::{
        ABI, Access, AccessFs, Ruleset, RulesetAttr, RulesetCreatedAttr, RulesetStatus,
        path_beneath_rules,
    };
    let abi = ABI::V5;
    let status = Ruleset::default()
        .handle_access(AccessFs::from_all(abi))?
        .create()?
        .add_rules(path_beneath_rules(&allowed.read, AccessFs::from_read(abi)))?
        .add_rules(path_beneath_rules(&allowed.write, AccessFs::from_all(abi)))?
        .restrict_self()?;
    Ok(match status.ruleset {
        RulesetStatus::FullyEnforced => Enforced::Fully,
        RulesetStatus::PartiallyEnforced => Enforced::Partly,
        RulesetStatus::NotEnforced => Enforced::Not,
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn worker_folders_come_from_the_gateways_environment() {
        let env = |key: &str| match key {
            "HOME" => Some("/data/users/u1".to_string()),
            "MERON_MEDIA_DIR" => Some("/dev/shm/cache/media-cache/u1/worker/media".to_string()),
            "TMPDIR" => Some("/dev/shm/cache/media-cache/u1/worker/tmp".to_string()),
            _ => None,
        };
        assert_eq!(
            worker_folders(env),
            vec![
                PathBuf::from("/data/users/u1"),
                PathBuf::from("/dev/shm/cache/media-cache/u1/worker"),
            ]
        );
        // Relative to the working folder, as the gateway's settings may be.
        let relative = |key: &str| (key == "HOME").then(|| "data/users/u1".to_string());
        assert_eq!(
            worker_folders(relative),
            vec![std::env::current_dir().unwrap().join("data/users/u1")]
        );
        // No folder of the root's, whatever the environment says.
        assert!(worker_folders(|key| (key == "HOME").then(|| "/".to_string())).is_empty());
    }

    #[test]
    fn private_paths_under_a_read_rule_are_found() {
        let read = vec![PathBuf::from("/usr"), PathBuf::from("/etc/ssl")];
        let private = |paths: &[&str]| paths.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(
            exposed(
                &read,
                &private(&[
                    "/var/lib/meron/master.key",
                    "/usr/local/etc/meron/master.key"
                ])
            ),
            Some((
                PathBuf::from("/usr/local/etc/meron/master.key"),
                Path::new("/usr")
            ))
        );
        assert_eq!(
            exposed(
                &read,
                &private(&["/etc/meron/master.key", "/var/lib/meron"])
            ),
            None
        );
        // Of /etc, only what lookups read is a rule: not the folder, nor
        // where TLS keys are kept.
        let rules = allowed(&[]).read;
        assert!(
            !rules
                .iter()
                .any(|rule| rule == Path::new("/etc") || rule == Path::new("/")),
            "{rules:?}"
        );
        let keys = private(&[
            "/etc/meron-server/master.key",
            "/etc/ssl/private/meron.key",
            "/etc/pki/tls/private/meron.key",
        ]);
        assert!(exposed(&rules, &keys).is_none(), "{rules:?}");
    }

    /// Run in a child process (the sandbox is for good): it writes its own
    /// folder, and neither reads nor writes beside it.
    #[test]
    #[ignore = "run by sandbox_keeps_a_worker_in_its_folders, in a process of its own"]
    fn sandboxed_child() {
        let Ok(root) = std::env::var("MERON_SANDBOX_TEST_ROOT") else {
            return;
        };
        let root = PathBuf::from(root);
        let own = root.join("own");
        let allowed = allowed(std::slice::from_ref(&own));
        if restrict(&allowed).unwrap() == Enforced::Not {
            println!("no-landlock");
            return;
        }
        std::fs::write(own.join("note"), b"mine").unwrap();
        assert_eq!(std::fs::read(own.join("note")).unwrap(), b"mine");
        let other = root.join("other");
        let denied = |result: std::io::Result<()>| {
            result.is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
        };
        assert!(
            denied(std::fs::read(other.join("secret")).map(drop)),
            "read beside"
        );
        assert!(
            denied(std::fs::write(other.join("planted"), b"x")),
            "write beside"
        );
        assert!(
            denied(std::fs::read_dir(&root).map(drop)),
            "list the parent"
        );
        // What any program reads, it still does.
        assert!(std::fs::read("/etc/hosts").is_ok() || !Path::new("/etc/hosts").exists());
        println!("sandboxed");
    }

    #[test]
    fn sandbox_keeps_a_worker_in_its_folders() {
        // A folder of its own, made here: create_dir fails on one that is
        // there already, which someone else could have made.
        let root = std::env::temp_dir().join(format!("meron-sandbox-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(root.join("own")).unwrap();
        std::fs::create_dir(root.join("other")).unwrap();
        std::fs::write(root.join("other/secret"), b"not yours").unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "sidecar::sandbox::tests::sandboxed_child",
                "--ignored",
                "--nocapture",
            ])
            .env("MERON_SANDBOX_TEST_ROOT", &root)
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&root);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "child failed: {stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            stdout.contains("sandboxed") || stdout.contains("no-landlock"),
            "child ran no test: {stdout}"
        );
    }
}
