//! What a worker may take of the machine (`MERON_WORKER=1`, Linux), set before
//! the runtime starts any thread: a bound on its memory, and a place behind
//! the gateway for the processor and when memory runs out. They need no
//! rights and no cgroup of its own, so they hold in a container too. They keep
//! a worker that grows or spins on a crafted message from taking the server
//! down; the service's own limits bound them all together.

/// Applies the limits. Exits when the bound on memory can't be set: a worker
/// asked to have one doesn't run without.
#[cfg(target_os = "linux")]
pub(crate) fn apply() {
    // Of the processor, what the gateway leaves.
    // SAFETY: integer arguments only.
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
    // Out of memory, the kernel ends a worker before the gateway, which holds
    // everyone's sessions. As if it used half the memory more.
    let _ = std::fs::write("/proc/self/oom_score_adj", "500");
    let Some(memory) = std::env::var_os("MERON_WORKER_MEMORY") else {
        return;
    };
    let fail = |message: String| -> ! {
        meron_core::elog!("meron-core: worker memory limit: {message}");
        std::process::exit(1);
    };
    let Some(bytes) = memory.to_str().and_then(|value| value.parse().ok()) else {
        fail(format!("{memory:?} is no number of bytes"));
    };
    // What it allocates (its heap and its threads' stacks), not the files and
    // libraries it maps. An allocation past it ends the worker alone.
    let limit = libc::rlimit {
        rlim_cur: bytes,
        rlim_max: bytes,
    };
    // SAFETY: a struct that outlives the call.
    if unsafe { libc::setrlimit(libc::RLIMIT_DATA, &limit) } != 0 {
        fail(std::io::Error::last_os_error().to_string());
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn apply() {}
