//! Whether a mail server answers where mail setup found it, so the account
//! form is filled only with servers that work. A check opens the connection,
//! makes sure the certificate is valid for the host's name and reads the
//! server's greeting; no address or password is sent.

use futures::FutureExt;
use futures::future::{BoxFuture, Shared};
use futures::stream::{FuturesUnordered, StreamExt};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

/// How long one connection may take, up to the greeting or the STARTTLS
/// handshake. Short, as the user waits; a server that slow isn't offered.
const CHECK_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Protocol {
    Imap,
    Smtp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(rename = "DiscoverySecurity")
)]
#[serde(rename_all = "lowercase")]
pub(super) enum Security {
    Tls,
    Starttls,
}

impl Security {
    /// What a port is usually spoken with.
    pub(super) fn for_port(port: u16) -> Self {
        match port {
            143 | 587 | 25 => Security::Starttls,
            _ => Security::Tls,
        }
    }

    fn other(self) -> Self {
        match self {
            Security::Tls => Security::Starttls,
            Security::Starttls => Security::Tls,
        }
    }
}

/// The standard ports, implicit TLS first (RFC 8314).
pub(super) fn standard_ports(protocol: Protocol) -> [(u16, Security); 2] {
    match protocol {
        Protocol::Imap => [(993, Security::Tls), (143, Security::Starttls)],
        Protocol::Smtp => [(465, Security::Tls), (587, Security::Starttls)],
    }
}

/// Where to look for a server announced at `port` with `security`: as
/// announced, with the other TLS mode on the same port, then on the standard
/// ports. Port 25 is left out for SMTP: it carries mail between servers, and
/// many networks block it for clients.
pub(super) fn ports_to_try(
    protocol: Protocol,
    port: u16,
    security: Security,
) -> Vec<(u16, Security)> {
    let mut ports = match (protocol, port) {
        (Protocol::Smtp, 25) => Vec::new(),
        _ => vec![(port, security), (port, security.other())],
    };
    for candidate in standard_ports(protocol) {
        if !ports.contains(&candidate) {
            ports.push(candidate);
        }
    }
    ports
}

/// A mail server: its host, port and how it is spoken to.
pub(super) type Server = (String, u16, Security);

type Key = (String, u16, Protocol, Security);

/// The checks of one lookup. Several sources often lead to the same server
/// (the provider's file, its SRV records and its MX host), which is then
/// asked only once.
#[derive(Default)]
pub(super) struct Checks {
    running: Mutex<HashMap<Key, Shared<BoxFuture<'static, bool>>>>,
}

impl Checks {
    /// Whether `host` answers as a `protocol` server on `port` with `security`.
    pub(super) async fn answers(
        &self,
        host: &str,
        port: u16,
        protocol: Protocol,
        security: Security,
    ) -> bool {
        let key = (host.to_ascii_lowercase(), port, protocol, security);
        let check = {
            let mut running = self.running.lock().unwrap();
            running
                .entry(key.clone())
                .or_insert_with(|| {
                    let (host, port, protocol, security) = key;
                    async move {
                        tokio::time::timeout(CHECK_TIMEOUT, greet(&host, port, protocol, security))
                            .await
                            .is_ok_and(|greeted| greeted.is_ok())
                    }
                    .boxed()
                    .shared()
                })
                .clone()
        };
        check.await
    }

    /// The first of `servers` that answers, in their order.
    pub(super) async fn first_answering(
        &self,
        protocol: Protocol,
        servers: &[Server],
    ) -> Option<Server> {
        first_ranked(
            servers
                .iter()
                .map(|(host, port, security)| {
                    async move {
                        self.answers(host, *port, protocol, *security)
                            .await
                            .then(|| (host.clone(), *port, *security))
                    }
                    .boxed()
                })
                .collect(),
        )
        .await
    }
}

/// The result of the first of `futures` that gives one, in their order: all
/// run at once, and one is taken as soon as all before it have given none,
/// without waiting for those after it.
pub(super) async fn first_ranked<T>(futures: Vec<BoxFuture<'_, Option<T>>>) -> Option<T> {
    let mut results: Vec<Option<Option<T>>> = futures.iter().map(|_| None).collect();
    let mut running: FuturesUnordered<_> = futures
        .into_iter()
        .enumerate()
        .map(|(rank, future)| future.map(move |result| (rank, result)))
        .collect();
    while let Some((rank, result)) = running.next().await {
        results[rank] = Some(result);
        for slot in results.iter_mut() {
            match slot {
                None => break,
                Some(None) => continue,
                Some(found) => return found.take(),
            }
        }
    }
    None
}

async fn greet(
    host: &str,
    port: u16,
    protocol: Protocol,
    security: Security,
) -> anyhow::Result<()> {
    let proxy = crate::proxy::global();
    let tcp = crate::imap::open_socket(host, port, proxy.as_ref()).await?;
    match security {
        // The cleartext greeting is read on the way, and a server that
        // agrees to STARTTLS and then shows a valid certificate is enough.
        Security::Starttls => {
            let tcp = match protocol {
                Protocol::Imap => crate::imap::starttls_socket(tcp).await?,
                Protocol::Smtp => crate::smtp::starttls_socket(tcp).await?,
            };
            handshake(host, tcp).await?;
        }
        Security::Tls => {
            let tls = handshake(host, tcp).await?;
            // Bytes, not text: a greeting may be in Latin-1.
            let mut line = Vec::new();
            BufReader::new(tls.take(512))
                .read_until(b'\n', &mut line)
                .await?;
            anyhow::ensure!(is_greeting(protocol, &line), "no {protocol:?} greeting");
        }
    }
    Ok(())
}

async fn handshake(
    host: &str,
    tcp: tokio::net::TcpStream,
) -> anyhow::Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>> {
    let name = rustls::pki_types::ServerName::try_from(host.to_string())?;
    Ok(crate::tls::connector(None)?.connect(name, tcp).await?)
}

fn is_greeting(protocol: Protocol, line: &[u8]) -> bool {
    match protocol {
        Protocol::Imap => {
            let line = line.to_ascii_uppercase();
            line.starts_with(b"* OK") || line.starts_with(b"* PREAUTH")
        }
        Protocol::Smtp => line.starts_with(b"220"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_follow_the_announcement_then_the_standard() {
        use Security::*;
        assert_eq!(
            ports_to_try(Protocol::Imap, 993, Tls),
            [(993, Tls), (993, Starttls), (143, Starttls)]
        );
        // An SRV record that says _imaps on the STARTTLS port.
        assert_eq!(
            ports_to_try(Protocol::Imap, 143, Tls),
            [(143, Tls), (143, Starttls), (993, Tls)]
        );
        assert_eq!(
            ports_to_try(Protocol::Smtp, 25, Starttls),
            [(465, Tls), (587, Starttls)]
        );
    }

    #[test]
    fn greetings_are_recognized() {
        assert!(is_greeting(
            Protocol::Imap,
            b"* OK [CAPABILITY IMAP4rev1] ready\r\n"
        ));
        assert!(is_greeting(Protocol::Imap, b"* PREAUTH welcome\r\n"));
        assert!(is_greeting(
            Protocol::Imap,
            b"* OK Dovecot bereit f\xfcr Sie\r\n"
        ));
        assert!(!is_greeting(
            Protocol::Imap,
            b"220 mail.example.org ESMTP\r\n"
        ));
        assert!(is_greeting(
            Protocol::Smtp,
            b"220 mail.example.org ESMTP\r\n"
        ));
        assert!(!is_greeting(Protocol::Smtp, b"* OK ready\r\n"));
        assert!(!is_greeting(
            Protocol::Smtp,
            b"HTTP/1.1 400 Bad Request\r\n"
        ));
    }

    #[tokio::test]
    async fn first_ranked_waits_only_for_those_before_it() {
        let slow = async {
            tokio::time::sleep(Duration::from_secs(60)).await;
            Some(3)
        };
        let found = tokio::time::timeout(
            Duration::from_secs(5),
            first_ranked(vec![
                async { None }.boxed(),
                async {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    Some(2)
                }
                .boxed(),
                slow.boxed(),
            ]),
        )
        .await
        .expect("didn't wait for the slow one");
        assert_eq!(found, Some(2));

        let earlier_wins = first_ranked(vec![
            async {
                tokio::time::sleep(Duration::from_millis(50)).await;
                Some(1)
            }
            .boxed(),
            async { Some(2) }.boxed(),
        ])
        .await;
        assert_eq!(earlier_wins, Some(1));
        assert_eq!(first_ranked::<u8>(vec![async { None }.boxed()]).await, None);
    }

    #[tokio::test]
    async fn a_closed_port_does_not_answer() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let checks = Checks::default();
        assert!(
            !checks
                .answers("127.0.0.1", port, Protocol::Imap, Security::Tls)
                .await
        );
        assert!(
            !checks
                .answers("127.0.0.1", port, Protocol::Smtp, Security::Starttls)
                .await
        );
    }
}
