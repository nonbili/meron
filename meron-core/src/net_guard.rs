//! Which addresses the core connects to for mail, where its host says: a
//! multi-user server's worker reaches a server a user named only on the
//! public internet, unless the server's administrator allows private hosts.
//! Checked on the addresses a name resolves to as each connection is made,
//! so a name that resolves elsewhere later is checked again.

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::OnceLock;

/// The host's rule: trusted servers (its administrator's own) are reached
/// wherever they are, the others on public addresses only.
#[derive(Debug, Default)]
pub struct NetGuard {
    /// Servers reached wherever they are, as (lower-case host, port).
    pub trusted: HashSet<(String, u16)>,
}

static GUARD: OnceLock<NetGuard> = OnceLock::new();

/// Have every mail connection from now on follow `guard`; the first call
/// counts. Without one, the core connects anywhere, as an app on the
/// user's own device does.
pub fn install(guard: NetGuard) {
    let _ = GUARD.set(guard);
}

/// Whether a guard is installed.
pub(crate) fn installed() -> bool {
    GUARD.get().is_some()
}

/// What the guard refuses, recognisable in an error's chain.
#[derive(Debug)]
pub struct PrivateHost(pub String);

impl std::fmt::Display for PrivateHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} is on a private network, which this server doesn't connect to",
            self.0
        )
    }
}

impl std::error::Error for PrivateHost {}

/// The addresses of `host` the core may connect to: all, but where a guard
/// is installed and doesn't trust the server, the public ones only, and an
/// error when none is.
pub(crate) fn allowed(
    host: &str,
    port: u16,
    addrs: Vec<SocketAddr>,
) -> Result<Vec<SocketAddr>, PrivateHost> {
    match GUARD.get() {
        Some(guard) => filter(guard, host, port, addrs),
        None => Ok(addrs),
    }
}

fn filter(
    guard: &NetGuard,
    host: &str,
    port: u16,
    addrs: Vec<SocketAddr>,
) -> Result<Vec<SocketAddr>, PrivateHost> {
    let name = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if guard.trusted.contains(&(name, port)) {
        return Ok(addrs);
    }
    let public: Vec<SocketAddr> = addrs
        .into_iter()
        .filter(|addr| !private_addr(addr.ip()))
        .collect();
    if public.is_empty() {
        return Err(PrivateHost(host.to_string()));
    }
    Ok(public)
}

type Resolved = ureq::unversioned::resolver::ResolvedSocketAddrs;

/// The resolver of the core's HTTP agents: ureq's own, with what it finds
/// passed through the guard, so an HTTP request (an autoconfig file, and
/// each redirect after it) reaches only what a mail connection may.
#[derive(Debug, Default)]
pub(crate) struct GuardedResolver(ureq::unversioned::resolver::DefaultResolver);

impl ureq::unversioned::resolver::Resolver for GuardedResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<Resolved, ureq::Error> {
        let found = self.0.resolve(uri, config, timeout)?;
        let Some(guard) = GUARD.get() else {
            return Ok(found);
        };
        filter_resolved(guard, uri, &found).map_err(|refused| {
            ureq::Error::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                refused,
            ))
        })
    }
}

/// The port an HTTP request to `uri` goes to.
pub(crate) fn uri_port(uri: &ureq::http::Uri) -> u16 {
    uri.port_u16()
        .unwrap_or(if uri.scheme_str() == Some("http") {
            80
        } else {
            443
        })
}

/// What `guard` lets an HTTP request to `uri` reach of the addresses found.
fn filter_resolved(
    guard: &NetGuard,
    uri: &ureq::http::Uri,
    found: &Resolved,
) -> Result<Resolved, PrivateHost> {
    let host = uri.host().unwrap_or_default();
    let port = uri_port(uri);
    let mut out = Resolved::from_fn(|_| SocketAddr::from(([0, 0, 0, 0], 0)));
    for addr in filter(guard, host, port, found.to_vec())? {
        out.push(addr);
    }
    Ok(out)
}

/// Whether `ip` is no public internet address: one of the machine itself,
/// its network, a link (where cloud metadata services answer), or none.
pub fn private_addr(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => private_v4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => private_v4(v4),
            None => private_v6(v6),
        },
    }
}

fn private_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || a == 0
        // Shared address space (carrier NAT, some networks inside).
        || (a == 100 && (64..128).contains(&b))
}

fn private_v6(ip: Ipv6Addr) -> bool {
    let first = ip.segments()[0];
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        // Unique local, fc00::/7.
        || (first & 0xfe00) == 0xfc00
        // Link-local, fe80::/10.
        || (first & 0xffc0) == 0xfe80
        // IPv4-compatible, ::a.b.c.d (deprecated, never public).
        || ip.segments()[..6].iter().all(|segment| *segment == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(ip: &str) -> SocketAddr {
        SocketAddr::new(ip.parse().unwrap(), 993)
    }

    #[test]
    fn http_requests_are_guarded_as_mail_connections_are() {
        let guard = NetGuard {
            trusted: HashSet::from([("mail.lan".to_string(), 443)]),
        };
        let check = |uri: &str, ips: &[&str]| {
            let mut found = Resolved::from_fn(|_| SocketAddr::from(([0, 0, 0, 0], 0)));
            for ip in ips {
                found.push(SocketAddr::new(ip.parse().unwrap(), 443));
            }
            filter_resolved(&guard, &uri.parse().unwrap(), &found).map(|addrs| addrs.to_vec())
        };
        // A name that leads to the machine, its network or a cloud's
        // metadata service is refused, on any port.
        assert!(check("https://autoconfig.example.org/", &["127.0.0.1"]).is_err());
        assert!(check("http://example.org:8080/", &["169.254.169.254"]).is_err());
        // Of a name with both, only the public addresses are kept.
        assert_eq!(
            check("https://example.org/", &["10.0.0.1", "93.184.216.34"]).unwrap(),
            vec![SocketAddr::new("93.184.216.34".parse().unwrap(), 443)]
        );
        // A trusted server is reached wherever it is.
        assert!(check("https://mail.lan/", &["192.168.1.2"]).is_ok());
    }

    #[test]
    fn private_addresses() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.11.111",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "::1",
            "::",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
        ] {
            assert!(private_addr(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["93.184.216.34", "1.1.1.1", "2606:4700::1111", "100.128.0.1"] {
            assert!(!private_addr(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn keeps_public_addresses_and_trusts_listed_servers() {
        let guard = NetGuard {
            trusted: [("imap.example.com".to_string(), 993)].into(),
        };
        let mixed = vec![addr("10.0.0.1"), addr("93.184.216.34")];
        assert_eq!(
            filter(&guard, "mail.example.org", 993, mixed.clone()).unwrap(),
            vec![addr("93.184.216.34")]
        );
        assert!(filter(&guard, "intranet", 993, vec![addr("192.168.1.2")]).is_err());
        // Trusted by host and port, however the name is spelled.
        assert_eq!(
            filter(&guard, "IMAP.example.com.", 993, mixed.clone()).unwrap(),
            mixed
        );
        assert!(filter(&guard, "imap.example.com", 143, vec![addr("10.0.0.1")]).is_err());
    }
}
