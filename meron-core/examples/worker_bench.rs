//! Measures what a short-lived core worker (`MERON_WORKER=1`, see
//! src/sidecar/worker.rs) costs: how long it takes from start to `ready`, to
//! the first thread list and to an opened thread, and how much memory it holds
//! by then, against a profile of cached headers only (no bodies), as a
//! multi-user server would keep.
//!
//!   cargo build --release --bin meron-core --example worker_bench
//!   target/release/examples/worker_bench gen <dir> <messages>
//!   target/release/examples/worker_bench run <dir> [runs]
//!   BENCH_IMAP=host:port:user:password target/release/examples/worker_bench gen-imap <dir>
//!   BENCH_IMAP=... target/release/examples/worker_bench sync <dir> <folder> [runs]
//!
//! `gen-imap` makes an empty profile whose account is a real (plaintext) IMAP
//! server, and `sync` times syncing one folder of it in a fresh worker: the
//! first run fetches the newest headers, later runs what changed since. The
//! password goes to each worker in its bootstrap line, never into the profile.
//!
//! `run` starts `meron-core` from beside this example (target/release) unless
//! MERON_CORE_BIN names another. The account points at a closed local port, so
//! nothing reaches a real server; reads pass `refresh: false`.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use meron_core::imap::{Creds, Folder, MessageHeader, Recipient};
use meron_core::store;
use serde_json::{Value, json};

const ACCOUNT: &str = "bench";
const FIRST_NAMES: &[&str] = &[
    "Ada", "Ben", "Chloe", "Dev", "Eva", "Finn", "Gia", "Hugo", "Iris", "Jon",
];
const LAST_NAMES: &[&str] = &[
    "Arden", "Brook", "Castle", "Dale", "Ember", "Frost", "Grove", "Hale",
];
const TOPICS: &[&str] = &[
    "Quarterly report",
    "Lunch on Friday",
    "Invoice",
    "Design review",
    "Travel plans",
    "Release notes",
    "Team offsite",
    "Contract draft",
    "Weekly sync",
    "Shipping update",
];

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("gen") if args.len() == 4 => generate(Path::new(&args[2]), args[3].parse()?),
        Some("gen-imap") if args.len() == 3 => generate_imap(Path::new(&args[2])),
        Some("sync") if args.len() >= 4 => {
            let runs = args.get(4).map(|n| n.parse()).transpose()?.unwrap_or(3);
            sync(Path::new(&args[2]), &args[3], runs)
        }
        Some("run") if args.len() >= 3 => {
            let runs = args.get(3).map(|n| n.parse()).transpose()?.unwrap_or(5);
            run(Path::new(&args[2]), runs)
        }
        _ => bail!(
            "usage: worker_bench gen <dir> <messages> | run <dir> [runs] | gen-imap <dir> | sync <dir> <folder> [runs]"
        ),
    }
}

fn generate(dir: &Path, count: u32) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let db = dir.join("meron.db");
    if db.exists() {
        bail!("{} exists", db.display());
    }
    let conn = store::open_at(&db)?;
    let meta = store::AccountMeta {
        engine: "mail".into(),
        provider: "imap".into(),
        email: "bench@example.com".into(),
        display_name: "Bench".into(),
        avatar_url: String::new(),
        sender_name: "Bench".into(),
    };
    // The password is handed to each worker in its bootstrap line.
    store::upsert_account(&conn, ACCOUNT, &meta, &closed_port_creds())?;
    let folders: Vec<Folder> = ["INBOX", "Sent"]
        .iter()
        .map(|name| Folder {
            name: name.to_string(),
            display_name: name.to_string(),
            ..Default::default()
        })
        .collect();
    store::upsert_folders(&conn, ACCOUNT, &folders)?;

    // Threads of one to five messages, newest last, spread over two years.
    let start = 1_700_000_000i64;
    let step = 2 * 365 * 24 * 3600 / i64::from(count.max(1));
    let mut inbox = Vec::new();
    let mut sent = Vec::new();
    let mut uid = 0u32;
    let mut thread = 0u32;
    while uid < count {
        thread += 1;
        let topic = TOPICS[thread as usize % TOPICS.len()];
        let root = format!("<t{thread}@bench.example>");
        let mut previous = String::new();
        for reply in 0..(1 + thread % 5) {
            if uid >= count {
                break;
            }
            uid += 1;
            let name = format!(
                "{} {}",
                FIRST_NAMES[(uid as usize * 7) % FIRST_NAMES.len()],
                LAST_NAMES[(uid as usize * 3) % LAST_NAMES.len()]
            );
            let from_self = reply % 3 == 2;
            let header = MessageHeader {
                uid,
                subject: if reply == 0 {
                    format!("{topic} #{thread}")
                } else {
                    format!("Re: {topic} #{thread}")
                },
                from_name: if from_self {
                    "Bench".into()
                } else {
                    name.clone()
                },
                from_addr: if from_self {
                    "bench@example.com".into()
                } else {
                    format!("{}@example.org", name.to_lowercase().replace(' ', "."))
                },
                date: start + i64::from(uid) * step,
                seen: uid + 200 < count,
                starred: uid.is_multiple_of(97),
                thread_key: root.clone(),
                message_id: if reply == 0 {
                    root.clone()
                } else {
                    format!("<m{uid}@bench.example>")
                },
                in_reply_to: previous.clone(),
                to: vec![Recipient {
                    name: "Bench".into(),
                    addr: "bench@example.com".into(),
                }],
                ..Default::default()
            };
            previous = header.message_id.clone();
            if from_self {
                sent.push(header)
            } else {
                inbox.push(header)
            }
        }
    }
    for (folder, headers) in [("INBOX", &inbox), ("Sent", &sent)] {
        for chunk in headers.chunks(2000) {
            store::upsert_messages(&conn, ACCOUNT, folder, chunk)?;
        }
    }
    drop(conn);
    let size: u64 = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok()?.metadata().ok())
        .map(|m| m.len())
        .sum();
    println!(
        "{count} headers ({} inbox, {} sent, {thread} threads), profile {:.1} MB",
        inbox.len(),
        sent.len(),
        size as f64 / 1e6
    );
    Ok(())
}

/// IMAP and SMTP on a port nothing listens on: any sync fails at once.
fn closed_port_creds() -> Creds {
    Creds {
        host: "127.0.0.1".into(),
        port: 9,
        user: "bench@example.com".into(),
        password: "unused".into(),
        tls: false,
        starttls: false,
        smtp_host: "127.0.0.1".into(),
        smtp_port: 9,
        smtp_tls: false,
        smtp_starttls: false,
        auth_type: "password".into(),
        access_token: None,
        refresh_token: None,
        token_expires_at: 0,
        oauth_client_id: String::new(),
        oauth_client_secret: String::new(),
        oauth_token_url: String::new(),
        oauth_scope: String::new(),
        proxy: Default::default(),
        cert_pin: None,
        smtp_cert_pin: None,
        rejected_grant: None,
    }
}

struct Worker {
    child: Child,
    stdin: ChildStdin,
    lines: std::sync::mpsc::Receiver<Value>,
    next_id: u64,
}

impl Worker {
    /// Start a worker on the profile in `dir`, handing it `password` for the
    /// benchmark account.
    fn start(bin: &Path, dir: &Path, password: &str) -> Result<Self> {
        let mut child = Command::new(bin)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", dir)
            .env("XDG_CONFIG_HOME", dir.join("config"))
            .env("XDG_CACHE_HOME", dir.join("cache"))
            .env("MERON_CORE_DB", dir.join("meron.db"))
            .env("MERON_ARCHIVE_DB", dir.join("archive.db"))
            .env("MERON_MEDIA_DIR", dir.join("media"))
            .env("MERON_SECURE_MEDIA_DIR", dir.join("secure-media"))
            .env("MERON_KEYRING", "off")
            .env("MERON_WORKER", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("start {}", bin.display()))?;
        let mut stdin = child.stdin.take().unwrap();
        let bootstrap =
            json!({ "bootstrap": { "secrets": { ACCOUNT: { "password": password } } } });
        writeln!(stdin, "{bootstrap}")?;
        stdin.flush()?;
        let stdout = child.stdout.take().unwrap();
        let (send, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if let Ok(value) = serde_json::from_str::<Value>(&line)
                    && send.send(value).is_err()
                {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            stdin,
            lines,
            next_id: 0,
        })
    }

    fn wait_event(&self, name: &str) -> Result<()> {
        loop {
            let line = self.lines.recv_timeout(Duration::from_secs(60))?;
            match line.get("event").and_then(Value::as_str) {
                Some(event) if event == name => return Ok(()),
                Some("core.fatal") => bail!("core.fatal: {line}"),
                _ => {}
            }
        }
    }

    /// Send a request without waiting for its answer; returns its id.
    fn send(&mut self, method: &str, params: Value) -> Result<u64> {
        self.next_id += 1;
        let id = self.next_id;
        writeln!(
            self.stdin,
            "{}",
            json!({ "id": id, "method": method, "params": params })
        )?;
        self.stdin.flush()?;
        Ok(id)
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.send(method, params)?;
        loop {
            let line = self.lines.recv_timeout(Duration::from_secs(60))?;
            if line.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(error) = line.get("error") {
                    bail!("{method}: {error}");
                }
                return Ok(line["result"].clone());
            }
        }
    }

    /// Resident memory now, in KB, as `ps` reports it.
    fn rss_kb(&self) -> Result<u64> {
        let out = Command::new("ps")
            .args(["-o", "rss=", "-p", &self.child.id().to_string()])
            .output()?;
        Ok(String::from_utf8_lossy(&out.stdout).trim().parse()?)
    }

    fn finish(mut self) -> Result<Duration> {
        let closing = Instant::now();
        drop(self.stdin);
        self.child.wait()?;
        Ok(closing.elapsed())
    }
}

fn run(dir: &Path, runs: usize) -> Result<()> {
    let dir = dir.canonicalize()?;
    let bin = core_bin()?;
    println!(
        "{:>4} {:>9} {:>9} {:>9} {:>9} {:>9} {:>8} {:>8}",
        "run", "ready", "list", "again", "thread", "search", "rss MB", "exit"
    );
    let mut totals = [0f64; 7];
    for n in 1..=runs {
        let started = Instant::now();
        let mut worker = Worker::start(&bin, &dir, "unused")?;
        worker.wait_event("ready")?;
        let ready = started.elapsed();

        let at = Instant::now();
        let page = worker.call(
            "messages.recent",
            json!({ "account": ACCOUNT, "folder": "INBOX", "limit": 50, "refresh": false, "group": true }),
        )?;
        let list = at.elapsed();
        let at = Instant::now();
        worker.call(
            "messages.recent",
            json!({ "account": ACCOUNT, "folder": "INBOX", "limit": 50, "refresh": false, "group": true }),
        )?;
        let again = at.elapsed();
        let (thread_key, thread_id) = first_thread(&page).context("no thread in the first page")?;

        // BENCH_THREAD_REPEAT opens the thread that many more times first, to
        // give a profiler (`sample <pid>`) something to watch.
        let repeat: usize = std::env::var("BENCH_THREAD_REPEAT")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        if repeat > 0 {
            eprintln!("worker pid {}", worker.child.id());
        }
        for _ in 0..repeat {
            expect_offline(worker.call(
                "messages.thread",
                json!({ "account": ACCOUNT, "folder": "INBOX", "thread_key": thread_key, "thread_id": thread_id, "limit": 20 }),
            ))?;
        }
        let at = Instant::now();
        // Bodies aren't cached, so this reaches for the (closed) server and
        // fails at once: it measures the local part of opening a thread.
        expect_offline(worker.call(
            "messages.thread",
            json!({ "account": ACCOUNT, "folder": "INBOX", "thread_key": thread_key, "thread_id": thread_id, "limit": 20 }),
        ))?;
        let thread = at.elapsed();

        let at = Instant::now();
        worker.call(
            "messages.recent",
            json!({ "account": ACCOUNT, "folder": "INBOX", "query": "invoice", "limit": 50, "refresh": false, "group": true }),
        )?;
        let search = at.elapsed();

        let rss = worker.rss_kb()? as f64 / 1024.0;
        let exit = worker.finish()?;
        let row = [
            ms(ready),
            ms(list),
            ms(again),
            ms(thread),
            ms(search),
            rss,
            ms(exit),
        ];
        for (total, value) in totals.iter_mut().zip(row) {
            *total += value;
        }
        println!(
            "{n:>4} {:>7.1}ms {:>7.1}ms {:>7.1}ms {:>7.1}ms {:>7.1}ms {:>8.1} {:>6.1}ms",
            row[0], row[1], row[2], row[3], row[4], row[5], row[6]
        );
    }
    let mean = totals.map(|total| total / runs as f64);
    println!(
        "mean {:>7.1}ms {:>7.1}ms {:>7.1}ms {:>7.1}ms {:>7.1}ms {:>8.1} {:>6.1}ms",
        mean[0], mean[1], mean[2], mean[3], mean[4], mean[5], mean[6]
    );
    Ok(())
}

/// `BENCH_IMAP`, as host, port, user and password.
fn imap_spec() -> Result<(String, u16, String, String)> {
    let spec = std::env::var("BENCH_IMAP").context("BENCH_IMAP=host:port:user:password")?;
    let mut parts = spec.splitn(4, ':');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(host), Some(port), Some(user), Some(password)) => {
            Ok((host.into(), port.parse()?, user.into(), password.into()))
        }
        _ => bail!("BENCH_IMAP=host:port:user:password"),
    }
}

fn generate_imap(dir: &Path) -> Result<()> {
    let (host, port, user, _) = imap_spec()?;
    std::fs::create_dir_all(dir)?;
    let db = dir.join("meron.db");
    if db.exists() {
        bail!("{} exists", db.display());
    }
    let conn = store::open_at(&db)?;
    let meta = store::AccountMeta {
        engine: "mail".into(),
        provider: "imap".into(),
        email: user.clone(),
        display_name: user.clone(),
        avatar_url: String::new(),
        sender_name: user.clone(),
    };
    let creds = Creds {
        host: host.clone(),
        port,
        user: user.clone(),
        smtp_host: host.clone(),
        ..closed_port_creds()
    };
    store::upsert_account(&conn, ACCOUNT, &meta, &creds)?;
    println!("profile for {user} at {host}:{port}");
    Ok(())
}

fn sync(dir: &Path, folder: &str, runs: usize) -> Result<()> {
    let (host, port, user, password) = imap_spec()?;
    let dir = dir.canonicalize()?;
    // The password goes wherever the profile's account points: only to the
    // server BENCH_IMAP names.
    let config: String = store::open_at(dir.join("meron.db"))?.query_row(
        "SELECT config FROM accounts WHERE id = ?1",
        [ACCOUNT],
        |row| row.get(0),
    )?;
    let config: Value = serde_json::from_str(&config)?;
    if config["host"] != host.as_str() || config["port"] != port || config["user"] != user.as_str()
    {
        bail!(
            "{} was made for another server or user than BENCH_IMAP names",
            dir.display()
        );
    }
    // The core calls the inbox INBOX, whatever case it was asked for.
    let folder = if folder.eq_ignore_ascii_case("inbox") {
        "INBOX"
    } else {
        folder
    };
    let bin = core_bin()?;
    println!(
        "{:>4} {:>9} {:>10} {:>8} {:>8}  result",
        "run", "ready", "sync", "rss MB", "cached"
    );
    for n in 1..=runs {
        let started = Instant::now();
        let mut worker = Worker::start(&bin, &dir, &password)?;
        worker.wait_event("ready")?;
        let ready = started.elapsed();
        let at = Instant::now();
        // The completion can come before the request's own answer: take both,
        // in either order.
        let id = worker.send(
            "messages.sync",
            json!({ "account": ACCOUNT, "folder": folder, "limit": 50 }),
        )?;
        let (mut answered, mut outcome) = (false, None);
        while !answered || outcome.is_none() {
            let line = worker.lines.recv_timeout(Duration::from_secs(600))?;
            if line.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(error) = line.get("error") {
                    bail!("messages.sync: {error}");
                }
                answered = true;
                continue;
            }
            let event = line
                .get("event")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let reported = line["detail"]["folder"].as_str().unwrap_or_default();
            let same_folder =
                reported == folder || (folder == "INBOX" && reported.eq_ignore_ascii_case("inbox"));
            if matches!(event, "mail.synced" | "mail.newMessages" | "mail.syncError") && same_folder
            {
                outcome = Some(format!("{event} {}", line["detail"]));
            }
        }
        let outcome = outcome.unwrap_or_default();
        let took = at.elapsed();
        let rss = worker.rss_kb()? as f64 / 1024.0;
        worker.finish()?;
        let conn = store::open_at(dir.join("meron.db"))?;
        let cached: i64 = conn.query_row(
            "SELECT count(*) FROM messages WHERE account = ?1 AND folder = ?2",
            [ACCOUNT, folder],
            |row| row.get(0),
        )?;
        let outcome: String = outcome.chars().take(90).collect();
        println!(
            "{n:>4} {:>7.1}ms {:>8.1}ms {rss:>8.1} {cached:>8}  {outcome}",
            ms(ready),
            ms(took)
        );
    }
    Ok(())
}

fn core_bin() -> Result<PathBuf> {
    Ok(match std::env::var_os("MERON_CORE_BIN") {
        Some(bin) => PathBuf::from(bin),
        None => std::env::current_exe()?
            .parent()
            .and_then(Path::parent)
            .unwrap()
            .join("meron-core"),
    })
}

/// A thread read's outcome when the account can't reach its server: done, or
/// failed for want of the server. Anything else is an error of the benchmark.
fn expect_offline(result: Result<Value>) -> Result<()> {
    match result {
        Ok(_) => Ok(()),
        Err(err)
            if ["127.0.0.1:9", "needs reconnect"]
                .iter()
                .any(|s| format!("{err:#}").contains(s)) =>
        {
            Ok(())
        }
        Err(err) => Err(err),
    }
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// The first card's thread key and id: the id ends in the key, base64-encoded.
fn first_thread(page: &Value) -> Option<(String, String)> {
    use base64::Engine as _;
    let id = page
        .get("threads")?
        .as_array()?
        .first()?
        .get("thread_id")?
        .as_str()?
        .to_string();
    let encoded = id.rsplit_once("#t.")?.1;
    let key = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(encoded)
        .ok()?;
    Some((String::from_utf8(key).ok()?, id))
}
