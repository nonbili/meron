//! The part of a worker's sandbox Landlock leaves out: the system calls it has
//! no use for and one taken over would. It changes no file's permissions or
//! owner (Landlock would let it, on any file of the system user's: another
//! user's folder, made unreadable, is lost to them), opens no socket (the gateway
//! connects for it, `net_broker`), starts no process (which would have a
//! memory limit of its own), and touches no other: the gateway and the other
//! users' workers run as the same system user, which may otherwise signal
//! them or lower their limits.
//!
//! A filter for good, for every thread started after it. Refused calls fail
//! (EPERM), for a library that only tries one to go on.

use libc::{
    BPF_ABS, BPF_ALU, BPF_AND, BPF_JEQ, BPF_JGE, BPF_JMP, BPF_K, BPF_LD, BPF_RET, BPF_W, c_long,
    sock_filter, sock_fprog,
};

/// The architecture's name to seccomp (linux/audit.h).
#[cfg(target_arch = "x86_64")]
const ARCH: Option<u32> = Some(0xc000_003e);
#[cfg(target_arch = "aarch64")]
const ARCH: Option<u32> = Some(0xc000_00b7);
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
const ARCH: Option<u32> = None;

/// Calls libc has no names for yet, or not on every architecture: the same
/// number everywhere.
const FCHMODAT2: c_long = 452;
const SETXATTRAT: c_long = 463;
const REMOVEXATTRAT: c_long = 466;
const FILE_SETATTR: c_long = 469;

/// Offsets in seccomp_data.
const NR: u32 = 0;
const ARCH_AT: u32 = 4;
/// The low half of an argument, on little-endian machines.
const fn arg(index: u32) -> u32 {
    16 + index * 8
}

const fn op(code: u32, k: u32, jt: u8, jf: u8) -> sock_filter {
    sock_filter {
        code: code as u16,
        jt,
        jf,
        k,
    }
}

const fn load(at: u32) -> sock_filter {
    op(BPF_LD | BPF_W | BPF_ABS, at, 0, 0)
}

const fn ret(k: u32) -> sock_filter {
    op(BPF_RET | BPF_K, k, 0, 0)
}

const ALLOW: sock_filter = ret(libc::SECCOMP_RET_ALLOW);

const fn refuse(errno: i32) -> sock_filter {
    ret(libc::SECCOMP_RET_ERRNO | errno as u32)
}

/// Goes on to the next instruction for `k`, else past `skip` of them.
const fn unless(k: u32, skip: u8) -> sock_filter {
    op(BPF_JMP | BPF_JEQ | BPF_K, k, 0, skip)
}

struct Filter(Vec<sock_filter>);

impl Filter {
    /// Refuses `call`.
    fn refuse(&mut self, call: c_long, errno: i32) {
        self.0.extend([unless(call as u32, 1), refuse(errno)]);
    }

    /// Refuses `call` where `flags`, its argument `index`, has any of `bits`;
    /// with `wanted`, where it lacks them.
    fn refuse_flags(&mut self, call: c_long, index: u32, bits: u32, wanted: bool) {
        let (set, unset) = if wanted {
            (ALLOW, refuse(libc::EPERM))
        } else {
            (refuse(libc::EPERM), ALLOW)
        };
        self.0.extend([
            unless(call as u32, 5),
            load(arg(index)),
            op(BPF_ALU | BPF_AND | BPF_K, bits, 0, 0),
            unless(0, 1),
            unset,
            set,
        ]);
    }

    /// Allows `call` on the process itself only, named by its first argument:
    /// `pid`, or for `zero` 0 too.
    fn only_itself(&mut self, call: c_long, pid: u32, zero: bool) {
        let own = if zero { 0 } else { pid };
        self.0.extend([
            unless(call as u32, 6),
            load(arg(0)),
            unless(pid, 1),
            ALLOW,
            unless(own, 1),
            ALLOW,
            refuse(libc::EPERM),
        ]);
    }
}

fn filter(arch: u32, pid: u32, brokered: bool) -> Vec<sock_filter> {
    let mut filter = Filter(vec![
        load(ARCH_AT),
        op(BPF_JMP | BPF_JEQ | BPF_K, arch, 1, 0),
        ret(libc::SECCOMP_RET_KILL_PROCESS),
        load(NR),
        // x86-64's second table of calls (x32), under numbers of their own.
        op(BPF_JMP | BPF_JGE | BPF_K, 0x4000_0000, 0, 1),
        refuse(libc::ENOSYS),
    ]);
    if brokered {
        for call in [
            libc::SYS_socket,
            libc::SYS_connect,
            libc::SYS_bind,
            libc::SYS_listen,
            libc::SYS_accept,
            libc::SYS_accept4,
        ] {
            filter.refuse(call, libc::EPERM);
        }
        // Stream pairs only, as the runtime makes: a datagram one can still be
        // sent from to any other socket of the system's that has a name.
        let not_stream = 0xe;
        filter.refuse_flags(libc::SYS_socketpair, 1, not_stream, false);
        // A send that connects first (TCP Fast Open) would take a connection
        // the gateway made elsewhere once closed.
        let fast_open = libc::MSG_FASTOPEN as u32;
        filter.refuse_flags(libc::SYS_sendto, 3, fast_open, false);
        filter.refuse_flags(libc::SYS_sendmsg, 2, fast_open, false);
        filter.refuse_flags(libc::SYS_sendmmsg, 3, fast_open, false);
    }
    for call in [
        // Does all the above, unseen by this filter.
        libc::SYS_io_uring_setup,
        libc::SYS_io_uring_enter,
        libc::SYS_io_uring_register,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_chmod,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_chown,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_lchown,
        libc::SYS_fchmod,
        libc::SYS_fchmodat,
        FCHMODAT2,
        libc::SYS_fchown,
        libc::SYS_fchownat,
        // Access lists are attributes.
        libc::SYS_setxattr,
        libc::SYS_lsetxattr,
        libc::SYS_fsetxattr,
        SETXATTRAT,
        libc::SYS_removexattr,
        libc::SYS_lremovexattr,
        libc::SYS_fremovexattr,
        REMOVEXATTRAT,
        FILE_SETATTR,
        libc::SYS_execve,
        libc::SYS_execveat,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_fork,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_vfork,
        // Memory no limit of a process's counts.
        libc::SYS_memfd_create,
        libc::SYS_ptrace,
        libc::SYS_process_vm_readv,
        libc::SYS_process_vm_writev,
        libc::SYS_pidfd_getfd,
        libc::SYS_pidfd_send_signal,
        libc::SYS_tkill,
        libc::SYS_setpriority,
        libc::SYS_sched_setscheduler,
        libc::SYS_sched_setparam,
        libc::SYS_sched_setattr,
        libc::SYS_sched_setaffinity,
        libc::SYS_ioprio_set,
    ] {
        filter.refuse(call, libc::EPERM);
    }
    // Its flags are in memory, where a filter can't look: absent, threads are
    // started with clone.
    filter.refuse(libc::SYS_clone3, libc::ENOSYS);
    filter.refuse_flags(libc::SYS_clone, 0, libc::CLONE_THREAD as u32, true);
    for call in [
        libc::SYS_kill,
        libc::SYS_tgkill,
        libc::SYS_rt_sigqueueinfo,
        libc::SYS_rt_tgsigqueueinfo,
    ] {
        filter.only_itself(call, pid, false);
    }
    filter.only_itself(libc::SYS_prlimit64, pid, true);
    filter.0.push(ALLOW);
    filter.0
}

/// Puts the filter on the calling thread, and those it starts from now on;
/// with `brokered`, the network's calls too. An error where the system has no
/// such filters.
pub(crate) fn restrict(brokered: bool) -> std::io::Result<()> {
    let Some(arch) = ARCH else {
        return Err(std::io::ErrorKind::Unsupported.into());
    };
    let filter = filter(arch, std::process::id(), brokered);
    let program = sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_ptr().cast_mut(),
    };
    // SAFETY: integer arguments, then a program that outlives the call.
    let done = unsafe {
        libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
            && libc::prctl(
                libc::PR_SET_SECCOMP,
                libc::SECCOMP_MODE_FILTER,
                &raw const program,
            ) == 0
    };
    if done {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};
    use std::os::fd::AsRawFd;

    /// Run in a child process: the filter is for good.
    #[test]
    #[ignore = "run by a_worker_has_only_its_own_calls, in a process of its own"]
    fn filtered_child() {
        if std::env::var_os("MERON_SECCOMP_TEST").is_none() {
            return;
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let given = TcpStream::connect(address).unwrap();
        let _accepted = listener.accept().unwrap();
        // SAFETY: getppid takes nothing.
        let parent = unsafe { libc::getppid() };
        let folder = std::env::temp_dir().join(format!("meron-seccomp-{}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        let store = folder.join("meron.db");
        std::fs::write(&store, b"mail").unwrap();
        restrict(true).unwrap();

        let refused = |what: &str, result: c_long| {
            let error = std::io::Error::last_os_error();
            assert_eq!(result, -1, "{what}");
            assert_eq!(error.raw_os_error(), Some(libc::EPERM), "{what}");
        };
        // SAFETY: calls the filter refuses before they look at an argument, or
        // harmless ones (signal 0, null limits).
        unsafe {
            for family in [
                libc::AF_INET,
                libc::AF_INET6,
                libc::AF_UNIX,
                libc::AF_NETLINK,
            ] {
                let socket = libc::syscall(libc::SYS_socket, family, libc::SOCK_STREAM, 0);
                refused("socket", socket);
            }
            let mut pair = [0; 2];
            for kind in [libc::SOCK_DGRAM, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC] {
                let made = libc::syscall(
                    libc::SYS_socketpair,
                    libc::AF_UNIX,
                    kind,
                    0,
                    pair.as_mut_ptr(),
                );
                refused("socketpair", made);
            }
            let stream = libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
            let made = libc::syscall(
                libc::SYS_socketpair,
                libc::AF_UNIX,
                stream,
                0,
                pair.as_mut_ptr(),
            );
            assert_eq!(made, 0, "stream pair");
            // Not even with a connection it was given.
            let fd = given.as_raw_fd();
            refused("connect", libc::syscall(libc::SYS_connect, fd, 0, 0));
            let open = libc::MSG_FASTOPEN;
            refused(
                "sendto",
                libc::syscall(libc::SYS_sendto, fd, 0, 0, open, 0, 0),
            );
            refused("sendmsg", libc::syscall(libc::SYS_sendmsg, fd, 0, open));
            refused("execve", libc::syscall(libc::SYS_execve, 0, 0, 0));
            refused(
                "clone",
                libc::syscall(libc::SYS_clone, libc::SIGCHLD, 0, 0, 0, 0),
            );
            refused("kill", libc::syscall(libc::SYS_kill, parent, 0));
            refused("kill all", libc::syscall(libc::SYS_kill, -1, 0));
            refused("kill group", libc::syscall(libc::SYS_kill, 0, 0));
            let limits = libc::syscall(libc::SYS_prlimit64, parent, libc::RLIMIT_NOFILE, 0, 0);
            refused("prlimit", limits);
            refused("io_uring", libc::syscall(libc::SYS_io_uring_setup, 1, 0));
            // On itself, both.
            let own = libc::getpid();
            assert_eq!(libc::syscall(libc::SYS_kill, own, 0), 0);
            for pid in [0, own] {
                let limits = libc::syscall(libc::SYS_prlimit64, pid, libc::RLIMIT_NOFILE, 0, 0);
                assert_eq!(limits, 0);
            }
        }
        assert!(std::process::Command::new("/bin/true").spawn().is_err());
        use std::os::unix::fs::PermissionsExt;
        let open = std::fs::Permissions::from_mode(0o777);
        assert!(std::fs::set_permissions(&store, open.clone()).is_err());
        let file = std::fs::File::open(&store).unwrap();
        assert!(file.set_permissions(open).is_err());
        let mode = std::fs::metadata(&store).unwrap().permissions().mode();
        assert_ne!(mode & 0o777, 0o777);
        // Asked by number: libc's own functions may not use them.
        unsafe {
            let path = std::ffi::CString::new(store.to_str().unwrap()).unwrap();
            let name = c"user.meron";
            let made = libc::syscall(FCHMODAT2, libc::AT_FDCWD, path.as_ptr(), 0o777, 0);
            refused("fchmodat2", made);
            let made = libc::syscall(libc::SYS_removexattr, path.as_ptr(), name.as_ptr());
            refused("removexattr", made);
            let made = libc::syscall(
                REMOVEXATTRAT,
                libc::AT_FDCWD,
                path.as_ptr(),
                0,
                name.as_ptr(),
            );
            refused("removexattrat", made);
        }
        // Its store is still copied, before an upgrade.
        let copy = meron_core::store::backup_database_files(&store)
            .unwrap()
            .unwrap();
        assert_eq!(std::fs::read(copy).unwrap(), b"mail");
        std::fs::remove_dir_all(&folder).unwrap();
        // What a worker does do: threads, its runtime, and the connections it
        // was given.
        std::thread::spawn(|| {}).join().unwrap();
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                use tokio::io::AsyncWriteExt;
                given.set_nonblocking(true).unwrap();
                let mut given = tokio::net::TcpStream::from_std(given).unwrap();
                given.write_all(b"hello").await.unwrap();
                tokio::task::spawn_blocking(|| {}).await.unwrap();
            });
        println!("filtered");
    }

    #[test]
    fn a_worker_has_only_its_own_calls() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "sidecar::seccomp::tests::filtered_child",
                "--ignored",
                "--nocapture",
            ])
            .env("MERON_SECCOMP_TEST", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("filtered"),
            "child failed: {stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
