//! Tiny leveled logger with a pluggable sink.
//!
//! Defaults to stderr — the desktop sidecar's stderr is captured by the bridge,
//! so existing behavior is preserved. Mobile hosts install a sink (see
//! `ffi::init`) that forwards records over the event channel to os_log / Logcat,
//! where the core's `eprintln!` output would otherwise be lost.

use std::sync::RwLock;

/// Diagnostic guard for selected database operations. Release the mutex before
/// logging so a slow log sink does not extend the database critical section.
pub struct TimedDbGuard<'a> {
    guard: Option<std::sync::MutexGuard<'a, rusqlite::Connection>>,
    acquired: std::time::Instant,
    wait: std::time::Duration,
    operation: &'static str,
}

pub fn timed_db_lock<'a>(
    db: &'a std::sync::Mutex<rusqlite::Connection>,
    operation: &'static str,
) -> TimedDbGuard<'a> {
    let started = std::time::Instant::now();
    let guard = db.lock().unwrap();
    TimedDbGuard {
        guard: Some(guard),
        acquired: std::time::Instant::now(),
        wait: started.elapsed(),
        operation,
    }
}

impl std::ops::Deref for TimedDbGuard<'_> {
    type Target = rusqlite::Connection;

    fn deref(&self) -> &Self::Target {
        self.guard.as_deref().unwrap()
    }
}

impl std::ops::DerefMut for TimedDbGuard<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.guard.as_deref_mut().unwrap()
    }
}

impl Drop for TimedDbGuard<'_> {
    fn drop(&mut self) {
        let held = self.acquired.elapsed();
        drop(self.guard.take());
        if let Some(level) = slow_level(held.max(self.wait)) {
            crate::mlog!(
                level,
                "db.timing",
                "operation={} lock_wait_ms={} held_ms={}",
                self.operation,
                self.wait.as_millis(),
                held.as_millis()
            );
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Debug => "DEBUG",
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Error => "ERROR",
        }
    }
}

type Sink = Box<dyn Fn(Level, &str, &str) + Send + Sync>;

/// Process-global log sink. `None` falls back to stderr.
static SINK: RwLock<Option<Sink>> = RwLock::new(None);

/// Level for a timing diagnostic: none under 100ms, Debug (development builds
/// only) up to a second, Warn past that, where a user would notice the delay.
pub fn slow_level(elapsed: std::time::Duration) -> Option<Level> {
    match elapsed.as_millis() {
        0..100 => None,
        100..1000 => Some(Level::Debug),
        _ => Some(Level::Warn),
    }
}

/// Whether a record at [level] should be produced by this binary.
///
/// Debug builds keep verbose diagnostics. Release builds drop Debug, so mobile
/// does not spend work formatting and forwarding routine trace data across FFI,
/// but keep Info: the low-volume lifecycle records (a mail watcher connecting,
/// new mail arriving) a sync problem can only be diagnosed from after the fact.
pub fn enabled(level: Level) -> bool {
    cfg!(debug_assertions) || !matches!(level, Level::Debug)
}

/// Install the log sink (replaces any previous one). Mobile hosts call this on
/// init so core logs reach the platform logger.
pub fn set_sink(sink: Sink) {
    *SINK.write().unwrap() = Some(sink);
}

/// Emit one record. Routes to the installed sink, or stderr when none is set.
pub fn emit(level: Level, tag: &str, message: &str) {
    if !enabled(level) {
        return;
    }
    let message = &*withhold_mail(message);
    if let Some(sink) = SINK.read().unwrap().as_ref() {
        sink(level, tag, message);
    } else {
        eprintln!("meron-core [{}] {tag}: {message}", level.as_str());
    }
}

/// `message` without the mail an IMAP parse error carries: the parser's
/// error holds the input it gave up on as a byte list (`input: [42, 32, ..]`)
/// and async-imap appends the whole response (`during parsing of "* 3
/// FETCH .."`), headers and body, which no log should keep. Both become
/// their lengths; the rest, the marker included, stays.
pub fn withhold_mail(message: &str) -> std::borrow::Cow<'_, str> {
    const INPUT: &str = "input: [";
    const PARSING: &str = " during parsing of ";
    if !message.contains(INPUT) && !message.contains(PARSING) {
        return std::borrow::Cow::Borrowed(message);
    }
    let mut out = String::with_capacity(message.len().min(1024));
    let mut rest = message;
    loop {
        let input = rest.find(INPUT);
        let parsing = rest.find(PARSING);
        match (input, parsing) {
            (Some(at), p) if p.is_none_or(|p| at < p) => {
                let list = &rest[at + INPUT.len()..];
                let len = list
                    .find(|c: char| !(c.is_ascii_digit() || c == ',' || c == ' '))
                    .unwrap_or(list.len());
                if list[len..].starts_with(']') {
                    let bytes = list[..len]
                        .split(',')
                        .filter(|b| !b.trim().is_empty())
                        .count();
                    out.push_str(&rest[..at]);
                    out.push_str(&format!("input: <{bytes} bytes>"));
                    rest = &list[len + 1..];
                } else {
                    out.push_str(&rest[..at + INPUT.len()]);
                    rest = list;
                }
            }
            (_, Some(at)) => {
                out.push_str(&rest[..at + PARSING.len()]);
                let quoted = &rest[at + PARSING.len()..];
                // A Rust debug string: up to the first quote no backslash
                // escapes, or to the end if it was cut short.
                let end = if let Some(body) = quoted.strip_prefix('"') {
                    let mut escaped = false;
                    body.char_indices()
                        .find(|&(_, c)| {
                            let close = c == '"' && !escaped;
                            escaped = c == '\\' && !escaped;
                            close
                        })
                        .map_or(quoted.len(), |(i, _)| i + 2)
                } else {
                    quoted.len()
                };
                out.push_str(&format!("<{end} bytes withheld>"));
                rest = &quoted[end..];
            }
            _ => break,
        }
    }
    out.push_str(rest);
    std::borrow::Cow::Owned(out)
}

/// `eprintln!` for the core's errors, with the mail an IMAP parse error
/// carries withheld ([`withhold_mail`]).
#[macro_export]
macro_rules! elog {
    ($($arg:tt)*) => {
        eprintln!("{}", $crate::log::withhold_mail(&format!($($arg)*)))
    };
}

/// `mlog!(Level::Warn, "tag", "text {}", value)` — formats lazily and routes
/// through [`emit`]. Prefer this over `eprintln!` in core so mobile sees it too.
#[macro_export]
macro_rules! mlog {
    ($level:expr, $tag:expr, $($arg:tt)*) => {
        {
            let level = $level;
            if $crate::log::enabled(level) {
                $crate::log::emit(level, $tag, &format!($($arg)*));
            }
        }
    };
}

/// Route panics through [`emit`] so they survive where stderr does not: on
/// mobile the host forwards them to Logcat / os_log and the shareable
/// diagnostic log, on desktop the sidecar's stderr already lands in meron.log.
/// The previous hook still runs afterwards, keeping the default backtrace.
///
/// Idempotent: repeated calls (each mobile `ffi::init`) install the hook once.
pub fn install_panic_hook() {
    static INSTALLED: std::sync::Once = std::sync::Once::new();
    INSTALLED.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let location = info
                .location()
                .map(|l| format!("{}:{}", l.file(), l.line()))
                .unwrap_or_else(|| "unknown location".to_string());
            let message = info
                .payload()
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| info.payload().downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "panic".to_string());
            let thread = std::thread::current();
            let thread = thread.name().unwrap_or("unnamed").to_string();
            emit(
                Level::Error,
                "panic",
                &format!("core panic in thread '{thread}' at {location}: {message}"),
            );
            previous(info);
        }));
    });
}

#[cfg(test)]
mod tests {
    use super::{Level, enabled, withhold_mail};

    #[test]
    fn mail_in_parse_errors_is_withheld() {
        let message = "sync: FETCH item: io: Error(Error { input: [42, 32, 51], code: TakeWhile1 }) \
                       during parsing of \"* 3 FETCH (UID 48 RFC822.HEADER {9}\\r\\nSubject: \\\"hi\\\"\" \
                       and then";
        assert_eq!(
            withhold_mail(message),
            "sync: FETCH item: io: Error(Error { input: <3 bytes>, code: TakeWhile1 }) \
             during parsing of <56 bytes withheld> and then"
        );
        // A response cut short is withheld to the end.
        assert_eq!(
            withhold_mail("x during parsing of \"* 1 FETCH (BODY"),
            "x during parsing of <16 bytes withheld>"
        );
        // Anything else passes untouched.
        assert!(matches!(
            withhold_mail("slow IMAP connect: 3000ms"),
            std::borrow::Cow::Borrowed(_)
        ));
        assert_eq!(withhold_mail("input: [not bytes]"), "input: [not bytes]");
    }

    #[test]
    fn release_policy_drops_only_debug() {
        assert_eq!(enabled(Level::Debug), cfg!(debug_assertions));
        assert!(enabled(Level::Info));
        assert!(enabled(Level::Warn));
        assert!(enabled(Level::Error));
    }

    #[test]
    fn timing_is_only_a_warning_once_a_user_would_notice() {
        use super::slow_level;
        use std::time::Duration;
        assert_eq!(slow_level(Duration::from_millis(99)), None);
        assert_eq!(slow_level(Duration::from_millis(700)), Some(Level::Debug));
        assert_eq!(slow_level(Duration::from_millis(1000)), Some(Level::Warn));
    }
}
