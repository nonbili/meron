//! Connections made by the host instead of the core: a multi-user server's
//! gateway connects for each worker, and the worker, which its sandbox lets
//! open no socket of its own (sidecar/sandbox.rs), gets the connected socket.
//! So which addresses it reaches (none on the gateway's own network) is
//! checked where a worker taken over by a crafted message can't change it.
//!
//! The two talk over a socket pair (SOCK_SEQPACKET: a packet a message) the
//! worker inherits. It asks `{"id":1,"op":"connect","host":"…","port":993}` or
//! `{"id":2,"op":"dns","name":"…","type":"MX"}` (SRV and TXT too), any number
//! at once, and hears `{"id":1}` with the socket attached (SCM_RIGHTS),
//! `{"id":2,"records":[…]}`, or `{"id":1,"error":"…","kind":"…"}`. The
//! gateway's side is server/broker.go.
//!
//! Without a broker (every app, and a worker of a gateway that has none) the
//! core connects by itself.

use anyhow::Result;
use hickory_resolver::TokioResolver;
use hickory_resolver::proto::rr::{RData, RecordType};

#[cfg(target_os = "linux")]
pub use linux::install;
#[cfg(target_os = "linux")]
pub(crate) use linux::{Broker, BrokerConnector, BrokerResolver, installed};

/// DNS lookups beyond addresses: the gateway's, or the system's resolver.
pub(crate) struct Dns(Option<TokioResolver>);

impl Dns {
    /// None when the system has no usable resolver.
    pub(crate) fn new() -> Option<Self> {
        #[cfg(target_os = "linux")]
        if installed().is_some() {
            return Some(Self(None));
        }
        let resolver = hickory_resolver::Resolver::builder_tokio()
            .ok()?
            .build()
            .ok()?;
        Some(Self(Some(resolver)))
    }

    /// The records of `kind` (MX, SRV or TXT) at `name`, a full name.
    pub(crate) async fn lookup(&self, name: &str, kind: RecordType) -> Result<Vec<RData>> {
        #[cfg(target_os = "linux")]
        if let Some(broker) = installed() {
            return broker.lookup(name, kind).await;
        }
        let Some(resolver) = &self.0 else {
            anyhow::bail!("no DNS resolver");
        };
        let found = resolver.lookup(name, kind).await?;
        Ok(found
            .answers()
            .iter()
            .map(|record| record.data.clone())
            .collect())
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use anyhow::{Context, Result, anyhow, bail};
    use hickory_resolver::proto::rr::rdata::{MX, SRV, TXT};
    use hickory_resolver::proto::rr::{Name, RData, RecordType};
    use serde::Deserialize;
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::io::{self, Read, Write};
    use std::net::TcpStream;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, OnceLock, mpsc};
    use std::time::Duration;
    use ureq::unversioned::resolver::{ResolvedSocketAddrs, Resolver};
    use ureq::unversioned::transport::{
        Buffers, ConnectionDetails, Connector, LazyBuffers, NextTimeout, Transport,
    };

    /// How long a blocking caller without a timeout of its own waits: over the
    /// gateway's own limit on a connection (server/broker.go).
    const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);

    static BROKER: OnceLock<Arc<Broker>> = OnceLock::new();

    /// The longest request the gateway reads (server/broker.go).
    const MAX_REQUEST: usize = 4 << 10;

    /// Have every connection from now on made by the host at the other end of
    /// `socket`.
    pub fn install(socket: OwnedFd) -> io::Result<()> {
        // SAFETY: F_SETFD on an open descriptor.
        if unsafe { libc::fcntl(socket.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let broker = Broker::start(socket)?;
        let _ = BROKER.set(broker);
        Ok(())
    }

    pub(crate) fn installed() -> Option<&'static Arc<Broker>> {
        BROKER.get()
    }

    #[derive(Debug, Default, Deserialize)]
    struct Answer {
        id: u64,
        #[serde(default)]
        error: Option<String>,
        #[serde(default)]
        kind: String,
        #[serde(default)]
        records: Vec<Record>,
        #[serde(skip)]
        socket: Option<OwnedFd>,
    }

    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct Record {
        priority: u16,
        weight: u16,
        port: u16,
        target: String,
        text: String,
    }

    type Waiter = Box<dyn FnOnce(Answer) + Send>;

    /// The core's end of the pair.
    pub(crate) struct Broker {
        socket: OwnedFd,
        next: AtomicU64,
        /// Who waits for each answer; None once the host is gone.
        waiting: Mutex<Option<HashMap<u64, Waiter>>>,
    }

    /// A request under way: dropped, answered or given up on, no one waits for
    /// it any more.
    struct Pending<'a> {
        broker: &'a Broker,
        id: u64,
    }

    impl Drop for Pending<'_> {
        fn drop(&mut self) {
            // Out of the lock before it is dropped, waking its caller.
            let _waiter = self
                .broker
                .waiting
                .lock()
                .unwrap()
                .as_mut()
                .and_then(|waiting| waiting.remove(&self.id));
        }
    }

    impl std::fmt::Debug for Broker {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("Broker")
        }
    }

    impl Broker {
        pub(super) fn start(socket: OwnedFd) -> io::Result<Arc<Self>> {
            let broker = Arc::new(Self {
                socket,
                next: AtomicU64::new(1),
                waiting: Mutex::new(Some(HashMap::new())),
            });
            let reader = broker.clone();
            std::thread::Builder::new()
                .name("net-broker".into())
                .spawn(move || {
                    while let Ok(Some(answer)) = receive(reader.socket.as_raw_fd()) {
                        let waiter = reader
                            .waiting
                            .lock()
                            .unwrap()
                            .as_mut()
                            .and_then(|waiting| waiting.remove(&answer.id));
                        if let Some(waiter) = waiter {
                            waiter(answer);
                        }
                    }
                    // Dropped, each tells its caller no answer will come.
                    reader.waiting.lock().unwrap().take();
                })?;
            Ok(broker)
        }

        /// Sends `request`, for `waiter` to hear its answer while what this
        /// returns is held.
        fn ask(&self, mut request: Value, waiter: Waiter) -> Result<Pending<'_>> {
            let id = self.next.fetch_add(1, Ordering::Relaxed);
            request["id"] = id.into();
            let packet = request.to_string();
            if packet.len() > MAX_REQUEST {
                bail!("the server's name is too long");
            }
            match self.waiting.lock().unwrap().as_mut() {
                Some(waiting) => waiting.insert(id, waiter),
                None => bail!("the server makes no more connections"),
            };
            let pending = Pending { broker: self, id };
            // Never waiting, on a thread of the runtime's: the gateway reads
            // each request at once, so there is room unless it is stuck.
            // SAFETY: a buffer that outlives the call, on an open socket.
            let sent = unsafe {
                libc::send(
                    self.socket.as_raw_fd(),
                    packet.as_ptr().cast(),
                    packet.len(),
                    libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT,
                )
            };
            if sent < 0 {
                return Err(io::Error::last_os_error()).context("ask the server for a connection");
            }
            Ok(pending)
        }

        async fn answer(&self, request: Value) -> Result<Answer> {
            let (send, receive) = tokio::sync::oneshot::channel();
            let _pending = self.ask(
                request,
                Box::new(move |answer| {
                    let _ = send.send(answer);
                }),
            )?;
            receive
                .await
                .context("the server makes no more connections")
        }

        /// A connection to `host`:`port`, made by the gateway.
        pub(crate) async fn connect(&self, host: &str, port: u16) -> Result<tokio::net::TcpStream> {
            let request = json!({ "op": "connect", "host": host, "port": port });
            let stream = connected(self.answer(request).await?, host)?;
            stream.set_nonblocking(true)?;
            Ok(tokio::net::TcpStream::from_std(stream)?)
        }

        /// [`Self::connect`], for blocking code.
        pub(crate) fn connect_blocking(
            &self,
            host: &str,
            port: u16,
            timeout: Option<Duration>,
        ) -> Result<TcpStream> {
            let (send, receive) = mpsc::channel();
            let _pending = self.ask(
                json!({ "op": "connect", "host": host, "port": port }),
                Box::new(move |answer| {
                    let _ = send.send(answer);
                }),
            )?;
            let answer = receive
                .recv_timeout(timeout.unwrap_or(ANSWER_TIMEOUT))
                .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))
                .context("tcp connect")?;
            let stream = connected(answer, host)?;
            stream.set_nonblocking(false)?;
            Ok(stream)
        }

        pub(crate) async fn lookup(&self, name: &str, kind: RecordType) -> Result<Vec<RData>> {
            let request = json!({ "op": "dns", "name": name, "type": kind.to_string() });
            let answer = self.answer(request).await?;
            if let Some(error) = answer.error {
                return Err(anyhow!(error)).context("dns lookup");
            }
            let target = |record: &Record| Name::from_ascii(&record.target).ok();
            Ok(answer
                .records
                .iter()
                .filter_map(|record| match kind {
                    RecordType::MX => Some(RData::MX(MX::new(record.priority, target(record)?))),
                    RecordType::SRV => Some(RData::SRV(SRV::new(
                        record.priority,
                        record.weight,
                        record.port,
                        target(record)?,
                    ))),
                    RecordType::TXT => {
                        Some(RData::TXT(TXT::from_bytes(vec![record.text.as_bytes()])))
                    }
                    _ => None,
                })
                .collect())
        }
    }

    /// The gateway couldn't look the server's name up.
    #[derive(Debug)]
    struct HostNotFound;

    impl std::fmt::Display for HostNotFound {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("dns lookup")
        }
    }

    /// The socket in `answer`, or its error as the core's own connecting would
    /// have had it.
    fn connected(answer: Answer, host: &str) -> Result<TcpStream> {
        if let Some(message) = answer.error {
            let error =
                |kind: io::ErrorKind| anyhow::Error::new(io::Error::new(kind, message.clone()));
            return Err(match answer.kind.as_str() {
                "private" => anyhow::Error::new(crate::net_guard::PrivateHost(host.to_string())),
                "dns" => error(io::ErrorKind::Other).context(HostNotFound),
                "refused" => error(io::ErrorKind::ConnectionRefused).context("tcp connect"),
                "unreachable" => error(io::ErrorKind::NetworkUnreachable).context("tcp connect"),
                "timeout" => error(io::ErrorKind::TimedOut).context("tcp connect"),
                _ => error(io::ErrorKind::Other).context("tcp connect"),
            });
        }
        let socket = answer.socket.context("the server sent no connection")?;
        Ok(TcpStream::from(socket))
    }

    /// The next answer, with the socket it came with; None once the host has
    /// closed its end.
    fn receive(socket: RawFd) -> io::Result<Option<Answer>> {
        let mut data = vec![0u8; 64 * 1024];
        // Room for one descriptor, aligned as cmsghdr must be.
        let mut control = [0u64; 8];
        loop {
            let mut part = libc::iovec {
                iov_base: data.as_mut_ptr().cast(),
                iov_len: data.len(),
            };
            // SAFETY: all zeroes is an empty msghdr.
            let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
            message.msg_iov = &mut part;
            message.msg_iovlen = 1;
            message.msg_control = control.as_mut_ptr().cast();
            message.msg_controllen = std::mem::size_of_val(&control) as _;
            // SAFETY: the buffers above outlive the call.
            let read = unsafe { libc::recvmsg(socket, &mut message, libc::MSG_CMSG_CLOEXEC) };
            if read < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }
            if read == 0 {
                return Ok(None);
            }
            let mut received = None;
            // SAFETY: walks the control messages the kernel wrote, as cmsg(3)
            // says; each descriptor in them is this process's to own.
            unsafe {
                let mut header = libc::CMSG_FIRSTHDR(&message);
                while !header.is_null() {
                    if (*header).cmsg_level == libc::SOL_SOCKET
                        && (*header).cmsg_type == libc::SCM_RIGHTS
                    {
                        let bytes = (*header).cmsg_len as usize - libc::CMSG_LEN(0) as usize;
                        let first = libc::CMSG_DATA(header).cast::<RawFd>();
                        for i in 0..bytes / std::mem::size_of::<RawFd>() {
                            let fd = OwnedFd::from_raw_fd(first.add(i).read_unaligned());
                            received = Some(fd);
                        }
                    }
                    header = libc::CMSG_NXTHDR(&message, header);
                }
            }
            match serde_json::from_slice::<Answer>(&data[..read as usize]) {
                Ok(mut answer) => {
                    answer.socket = received;
                    return Ok(Some(answer));
                }
                Err(e) => crate::elog!("meron-core: bad answer from the server: {e}"),
            }
        }
    }

    /// The resolver of HTTP requests the gateway connects: it resolves the
    /// name, so here there is only a placeholder.
    #[derive(Debug)]
    pub(crate) struct BrokerResolver;

    impl Resolver for BrokerResolver {
        fn resolve(
            &self,
            _: &ureq::http::Uri,
            _: &ureq::config::Config,
            _: NextTimeout,
        ) -> Result<ResolvedSocketAddrs, ureq::Error> {
            let unspecified = std::net::SocketAddr::from(([0, 0, 0, 0], 0));
            let mut placeholder = ResolvedSocketAddrs::from_fn(|_| unspecified);
            placeholder.push(unspecified);
            Ok(placeholder)
        }
    }

    /// Opens HTTP requests' connections through the gateway.
    #[derive(Debug)]
    pub(crate) struct BrokerConnector(pub(crate) Arc<Broker>);

    impl Connector<()> for BrokerConnector {
        type Out = BrokerTransport;

        fn connect(
            &self,
            details: &ConnectionDetails,
            _: Option<()>,
        ) -> Result<Option<Self::Out>, ureq::Error> {
            let host = details.uri.host().unwrap_or_default();
            let host = host.trim_start_matches('[').trim_end_matches(']');
            let port = crate::net_guard::uri_port(details.uri);
            let stream = self
                .0
                .connect_blocking(host, port, details.timeout.not_zero().map(|t| *t))
                .map_err(|e| {
                    if e.is::<HostNotFound>() {
                        return ureq::Error::HostNotFound;
                    }
                    if e.is::<crate::net_guard::PrivateHost>() {
                        // As the guard's own resolver says it.
                        let denied = io::ErrorKind::PermissionDenied;
                        return ureq::Error::Io(io::Error::new(denied, format!("{e:#}")));
                    }
                    let kind = e
                        .chain()
                        .find_map(|cause| cause.downcast_ref::<io::Error>())
                        .map(io::Error::kind);
                    match kind {
                        Some(io::ErrorKind::TimedOut) => {
                            ureq::Error::Timeout(details.timeout.reason)
                        }
                        kind => ureq::Error::Io(io::Error::new(
                            kind.unwrap_or(io::ErrorKind::Other),
                            format!("{e:#}"),
                        )),
                    }
                })?;
            stream.set_nodelay(true)?;
            Ok(Some(BrokerTransport {
                stream,
                buffers: LazyBuffers::new(
                    details.config.input_buffer_size(),
                    details.config.output_buffer_size(),
                ),
            }))
        }
    }

    /// ureq's own TCP transport, which it doesn't export.
    #[derive(Debug)]
    pub(crate) struct BrokerTransport {
        stream: TcpStream,
        buffers: LazyBuffers,
    }

    fn timed(error: io::Error, timeout: NextTimeout) -> ureq::Error {
        match error.kind() {
            // What a socket's own timeout gives.
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => {
                ureq::Error::Timeout(timeout.reason)
            }
            _ => ureq::Error::Io(error),
        }
    }

    impl Transport for BrokerTransport {
        fn buffers(&mut self) -> &mut dyn Buffers {
            &mut self.buffers
        }

        fn transmit_output(
            &mut self,
            amount: usize,
            timeout: NextTimeout,
        ) -> Result<(), ureq::Error> {
            self.stream
                .set_write_timeout(timeout.not_zero().map(|t| *t))?;
            let output = &self.buffers.output()[..amount];
            self.stream.write_all(output).map_err(|e| timed(e, timeout))
        }

        fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
            self.stream
                .set_read_timeout(timeout.not_zero().map(|t| *t))?;
            let input = self.buffers.input_append_buf();
            let read = self.stream.read(input).map_err(|e| timed(e, timeout))?;
            self.buffers.input_appended(read);
            Ok(read > 0)
        }

        fn is_open(&mut self) -> bool {
            // Open and quiet: a peek finds nothing to read, nor an end.
            if self.stream.set_nonblocking(true).is_err() {
                return false;
            }
            let quiet = matches!(
                self.stream.peek(&mut [0]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock
            );
            self.stream.set_nonblocking(false).is_ok() && quiet
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::net::TcpListener;

        /// A broker whose host answers each request as `host` says.
        fn broker(
            host: impl Fn(Value) -> (Value, Option<TcpStream>) + Send + 'static,
        ) -> Arc<Broker> {
            let mut pair = [0; 2];
            // SAFETY: socketpair writes the two descriptors, owned below.
            let (ours, theirs) = unsafe {
                assert_eq!(
                    libc::socketpair(
                        libc::AF_UNIX,
                        libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
                        0,
                        pair.as_mut_ptr()
                    ),
                    0
                );
                (OwnedFd::from_raw_fd(pair[0]), OwnedFd::from_raw_fd(pair[1]))
            };
            std::thread::spawn(move || {
                let mut data = [0u8; 4096];
                loop {
                    // SAFETY: a buffer that outlives the call.
                    let read = unsafe {
                        libc::recv(theirs.as_raw_fd(), data.as_mut_ptr().cast(), data.len(), 0)
                    };
                    if read <= 0 {
                        return;
                    }
                    let request: Value = serde_json::from_slice(&data[..read as usize]).unwrap();
                    let id = request["id"].clone();
                    if request["host"] == "hang-up.example" {
                        return;
                    }
                    let (mut answer, stream) = host(request);
                    answer["id"] = id;
                    send(theirs.as_raw_fd(), &answer.to_string(), stream.as_ref());
                }
            });
            Broker::start(ours).unwrap()
        }

        fn send(socket: RawFd, packet: &str, stream: Option<&TcpStream>) {
            let mut control = [0u64; 8];
            let mut part = libc::iovec {
                iov_base: packet.as_ptr() as *mut _,
                iov_len: packet.len(),
            };
            // SAFETY: as receive, the buffers outlive the call.
            unsafe {
                let mut message: libc::msghdr = std::mem::zeroed();
                message.msg_iov = &mut part;
                message.msg_iovlen = 1;
                if let Some(stream) = stream {
                    message.msg_control = control.as_mut_ptr().cast();
                    message.msg_controllen = libc::CMSG_SPACE(4) as _;
                    let header = libc::CMSG_FIRSTHDR(&message);
                    (*header).cmsg_level = libc::SOL_SOCKET;
                    (*header).cmsg_type = libc::SCM_RIGHTS;
                    (*header).cmsg_len = libc::CMSG_LEN(4) as _;
                    libc::CMSG_DATA(header)
                        .cast::<RawFd>()
                        .write_unaligned(stream.as_raw_fd());
                }
                assert!(libc::sendmsg(socket, &message, 0) >= 0);
            }
        }

        /// A host connecting everything to `listener`.
        fn connecting(listener: &TcpListener) -> Arc<Broker> {
            let addr = listener.local_addr().unwrap();
            broker(move |request| {
                assert_eq!(request["op"], "connect");
                (json!({}), Some(TcpStream::connect(addr).unwrap()))
            })
        }

        #[tokio::test]
        async fn mail_connections_are_the_hosts() {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let broker = connecting(&listener);
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream.write_all(b"* OK\r\n").unwrap();
                let mut said = [0; 4];
                stream.read_exact(&mut said).unwrap();
                said
            });
            let mut stream = broker.connect("imap.example.com", 993).await.unwrap();
            let mut greeting = [0; 6];
            stream.read_exact(&mut greeting).await.unwrap();
            assert_eq!(&greeting, b"* OK\r\n");
            stream.write_all(b"BYE!").await.unwrap();
            assert_eq!(&server.join().unwrap(), b"BYE!");
        }

        #[test]
        fn http_requests_go_over_the_hosts_connections() {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let broker = connecting(&listener);
            std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                for body in ["one", "two"] {
                    let mut head = Vec::new();
                    let mut byte = [0];
                    while !head.ends_with(b"\r\n\r\n") {
                        stream.read_exact(&mut byte).unwrap();
                        head.push(byte[0]);
                    }
                    let length = body.len();
                    write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n{body}"
                    )
                    .unwrap();
                }
                // Then says nothing until the client gives up.
                let _ = stream.read(&mut [0; 512]);
                std::thread::sleep(Duration::from_secs(2));
            });
            let agent = crate::proxy::broker_agent(broker, Default::default());
            let get = || {
                agent
                    .get("http://feeds.example.com/feed")
                    .config()
                    .timeout_global(Some(Duration::from_millis(500)))
                    .build()
                    .call()
                    .and_then(|mut answer| answer.body_mut().read_to_string())
            };
            // The second on the first's connection, kept open.
            assert_eq!(get().unwrap(), "one");
            assert_eq!(get().unwrap(), "two");
            assert!(matches!(get(), Err(ureq::Error::Timeout(_))));
        }

        #[tokio::test]
        async fn refusals_read_as_the_cores_own() {
            let broker = broker(|request| {
                let kind = request["host"].as_str().unwrap().split('.').next().unwrap();
                (json!({ "error": "no", "kind": kind }), None)
            });
            let refused = |host: &'static str| {
                let broker = broker.clone();
                async move { broker.connect(host, 25).await.unwrap_err() }
            };
            assert!(
                refused("private.example")
                    .await
                    .is::<crate::net_guard::PrivateHost>()
            );
            // Each but the first may pass, so what waits to be sent stays.
            for (host, says) in [
                ("dns.example", "dns lookup"),
                ("timeout.example", "tcp connect"),
                ("other.example", "tcp connect"),
            ] {
                let error = refused(host).await;
                assert_eq!(error.to_string(), says);
                let io = error.downcast_ref::<io::Error>().unwrap();
                assert!(crate::imap::retryable_connection_io(io), "{host}");
            }
            let agent = crate::proxy::broker_agent(broker.clone(), Default::default());
            let get = |host: &str| agent.get(format!("http://{host}/")).call().unwrap_err();
            assert!(matches!(get("dns.example"), ureq::Error::HostNotFound));
            assert!(matches!(
                get("private.example"),
                ureq::Error::Io(e) if e.kind() == io::ErrorKind::PermissionDenied
            ));
            assert!(crate::caldav::unreachable(&get("refused.example")));
            let error = refused("refused.example").await;
            assert_eq!(error.to_string(), "tcp connect");
            assert_eq!(
                error.downcast_ref::<io::Error>().unwrap().kind(),
                io::ErrorKind::ConnectionRefused
            );
            // Gone, the host leaves no one waiting, now or later.
            refused("hang-up.example").await;
            refused("late.example").await;
        }

        #[tokio::test]
        async fn requests_given_up_on_leave_nothing_waiting() {
            // The host's end, which reads nothing.
            let mut pair = [0; 2];
            // SAFETY: socketpair writes the two descriptors, owned here.
            let (ours, _theirs) = unsafe {
                let kind = libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC;
                assert_eq!(
                    libc::socketpair(libc::AF_UNIX, kind, 0, pair.as_mut_ptr()),
                    0
                );
                (OwnedFd::from_raw_fd(pair[0]), OwnedFd::from_raw_fd(pair[1]))
            };
            let broker = Broker::start(ours).unwrap();
            let waiting = || broker.waiting.lock().unwrap().as_ref().unwrap().len();
            let soon = Duration::from_millis(20);
            let connect = broker.connect("imap.example.com", 993);
            assert!(tokio::time::timeout(soon, connect).await.is_err());
            assert!(
                broker
                    .connect_blocking("example.com", 443, Some(soon))
                    .is_err()
            );
            assert!(broker.connect(&"x".repeat(MAX_REQUEST), 993).await.is_err());
            assert_eq!(waiting(), 0);
            // Its queue full, a request fails rather than wait for room.
            let full = (0..10_000).any(|_| {
                let asked = broker.ask(json!({ "op": "connect" }), Box::new(|_| {}));
                asked.is_err()
            });
            assert!(full);
            assert_eq!(waiting(), 0);
        }

        #[tokio::test]
        async fn dns_records_are_the_hosts() {
            let broker = broker(|request| {
                assert_eq!(request["op"], "dns");
                let records = match request["type"].as_str().unwrap() {
                    "MX" => json!([{ "priority": 10, "target": "mx.example.net." }]),
                    "SRV" => {
                        json!([{ "priority": 1, "weight": 2, "port": 993, "target": "imap.example.net." }])
                    }
                    _ => json!([{ "text": "path=/dav" }]),
                };
                (json!({ "records": records }), None)
            });
            let lookup = |kind| broker.lookup("example.com.", kind);
            let mx = lookup(RecordType::MX).await.unwrap();
            assert!(
                matches!(&mx[..], [RData::MX(mx)] if mx.preference == 10 && mx.exchange.to_ascii() == "mx.example.net.")
            );
            let srv = lookup(RecordType::SRV).await.unwrap();
            assert!(matches!(&srv[..], [RData::SRV(srv)] if srv.port == 993 && srv.weight == 2));
            let txt = lookup(RecordType::TXT).await.unwrap();
            assert!(matches!(&txt[..], [RData::TXT(txt)] if &*txt.txt_data[0] == b"path=/dav"));
        }
    }
}
