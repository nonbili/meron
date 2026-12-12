use super::mail_check::{self, Checks, Protocol, Security, Server};
use super::*;
use futures::FutureExt;
use futures::future::BoxFuture;
use hickory_resolver::proto::rr::RData;
use hickory_resolver::{Resolver, TokioResolver};
use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};
use std::time::Duration;
use url::form_urlencoded;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
enum DiscoverySignIn {
    Gmail,
    Outlook,
}

#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
struct AppPasswordHint {
    provider: &'static str,
    url: &'static str,
}

/// Server settings returned by `account.autodiscover`.
#[derive(Clone, Debug, Default, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DiscoveredMailSettings {
    imap_host: String,
    imap_port: u16,
    smtp_host: String,
    smtp_port: u16,
    username: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    provider_name: String,
    source: String,
    /// How each server is spoken to, when known: from a check, or for ports
    /// the client would otherwise take for implicit TLS (Proton Mail
    /// Bridge's 1143 and 1025 use STARTTLS).
    #[serde(skip_serializing_if = "Option::is_none")]
    imap_security: Option<Security>,
    #[serde(skip_serializing_if = "Option::is_none")]
    smtp_security: Option<Security>,
    /// Further servers the provider lists, in its order, to try when the
    /// first doesn't answer. IMAP servers come with the username each asks
    /// for, which replaces `username` when that server is taken.
    #[serde(skip)]
    imap_fallbacks: Vec<(Server, String)>,
    #[serde(skip)]
    smtp_fallbacks: Vec<Server>,
    /// The provider's sign-in (gmail, outlook) to offer instead of a password,
    /// which these providers mostly refuse.
    #[serde(skip_serializing_if = "Option::is_none")]
    sign_in: Option<DiscoverySignIn>,
    #[serde(skip_serializing_if = "Option::is_none")]
    app_password_hint: Option<AppPasswordHint>,
}

#[derive(Default)]
struct AutoconfigServer {
    server_type: String,
    hostname: String,
    port: u16,
    socket_type: String,
    username: String,
}

pub(crate) fn list_mobile_accounts(data_dir: &str) -> Result<Value, String> {
    with_mobile_db(data_dir, |conn| {
        let mut accounts = store::list_account_records(&conn).map_err(|err| err.to_string())?;
        let creds_by_id = store::load_accounts(&conn)
            .map_err(|err| err.to_string())?
            .into_iter()
            .collect::<std::collections::HashMap<_, _>>();
        for account in &mut accounts {
            if account.auth_type == "rss" {
                continue;
            }
            let needs_reconnect = creds_by_id
                .get(&account.id)
                .map(|creds| {
                    let mut creds = creds.clone();
                    load_mobile_secret(&conn, &account.id).apply_to(&mut creds);
                    account_needs_reconnect(&creds)
                })
                .unwrap_or(true);
            account.needs_reconnect = Some(needs_reconnect);
        }
        serde_json::to_value(store::AccountList { accounts }).map_err(|err| err.to_string())
    })
}

pub(crate) fn req_account_pref_id(params: &Value) -> Result<String, String> {
    req_str(params, "account")
        .or_else(|_| req_str(params, "account_id"))
        .or_else(|_| req_str(params, "id"))
}

pub(crate) fn remove_mobile_account(data_dir: &str, params: &Value) -> Result<Value, String> {
    let id = req_account_pref_id(params)?;
    let only_this_device = params
        .get("only_this_device")
        .map(|value| value.as_bool().ok_or("invalid only_this_device"))
        .transpose()?
        .unwrap_or(false);
    let result = with_mobile_db(data_dir, |conn| {
        // Alias SMTP passwords are this device's alone (never synced).
        for key in store::alias_smtp_secret_keys(&conn, &id) {
            let _ = store::delete_secret(&conn, &key);
        }
        if only_this_device {
            let directory = params
                .get("sync_directory")
                .cloned()
                .map(serde_json::from_value::<Vec<String>>)
                .transpose()
                .map_err(|err| err.to_string())?
                .unwrap_or_default();
            crate::sync::remove_account_only_here(&conn, &id, directory)
                .map_err(|err| err.to_string())?;
        } else {
            store::delete_account(&conn, &id).map_err(|err| err.to_string())?;
        }
        Ok(json!({ "ok": true }))
    })?;
    remove_mobile_account_media(data_dir, &id);
    crate::ffi::evict_engine_account(&id);
    Ok(result)
}

/// Server settings for an email address: a provider Meron knows, else what
/// [`discover`] finds, else a guess. Blocks on the network.
pub fn autodiscover_account(params: &Value) -> Result<Value, String> {
    let email = req_str(params, "email")?.trim().to_string();
    let Some((_, domain)) = email.rsplit_once('@') else {
        return Err("invalid email".to_string());
    };
    let domain = domain.trim().to_ascii_lowercase();
    if domain.is_empty() {
        return Err("invalid email".to_string());
    }

    let mut discovered = provider_mail_settings(&email, &domain)
        .or_else(|| discover(&email, &domain))
        .unwrap_or_else(|| DiscoveredMailSettings {
            imap_host: format!("imap.{domain}"),
            imap_port: 993,
            smtp_host: format!("smtp.{domain}"),
            smtp_port: 465,
            username: email.clone(),
            source: "guess".to_string(),
            ..Default::default()
        });
    discovered.app_password_hint = app_password_hint(&domain, &discovered.imap_host)
        .map(|(provider, url)| AppPasswordHint { provider, url });
    Ok(json!(discovered))
}

fn provider_mail_settings(email: &str, domain: &str) -> Option<DiscoveredMailSettings> {
    // The same servers accounts signing in with these providers use.
    let sign_in = |name, provider| {
        let mailbox = crate::oauth::mailbox(provider).expect("a sign-in provider");
        (
            name,
            mailbox.imap_host,
            mailbox.imap_port,
            mailbox.smtp_host,
            mailbox.smtp_port,
        )
    };
    let settings = match domain {
        // google.com, protonmail.ch and messagingengine.com also stand for
        // their providers' MX hosts, which own domains hosted there lead to:
        // Google Workspace and Microsoft 365 then offer their sign-in too.
        "gmail.com" | "googlemail.com" | "google.com" => sign_in("Gmail", "gmail"),
        "outlook.com" | "hotmail.com" | "live.com" | "msn.com" => sign_in("Outlook", "outlook"),
        "icloud.com" | "me.com" | "mac.com" => {
            ("iCloud", "imap.mail.me.com", 993, "smtp.mail.me.com", 587)
        }
        "yahoo.com" | "ymail.com" | "rocketmail.com" => (
            "Yahoo",
            "imap.mail.yahoo.com",
            993,
            "smtp.mail.yahoo.com",
            465,
        ),
        "aol.com" => ("AOL", "imap.aol.com", 993, "smtp.aol.com", 465),
        "fastmail.com" | "fastmail.fm" | "messagingengine.com" => (
            "Fastmail",
            "imap.fastmail.com",
            993,
            "smtp.fastmail.com",
            465,
        ),
        "proton.me" | "protonmail.com" | "protonmail.ch" => {
            ("Proton Mail Bridge", "127.0.0.1", 1143, "127.0.0.1", 1025)
        }
        _ => return None,
    };
    Some(DiscoveredMailSettings {
        provider_name: settings.0.to_string(),
        imap_host: settings.1.to_string(),
        imap_port: settings.2,
        smtp_host: settings.3.to_string(),
        smtp_port: settings.4,
        username: email.to_string(),
        source: "known".to_string(),
        imap_security: (settings.0 == "Proton Mail Bridge").then_some(Security::Starttls),
        smtp_security: (settings.0 == "Proton Mail Bridge").then_some(Security::Starttls),
        sign_in: match settings.0 {
            "Gmail" => Some(DiscoverySignIn::Gmail),
            "Outlook" => Some(DiscoverySignIn::Outlook),
            _ => None,
        },
        ..Default::default()
    })
}

/// Settings for a domain Meron doesn't know, from the first of these sources
/// that has some:
///
/// 1. the domain's own autoconfig, at its subdomain or its well-known URL
/// 2. Thunderbird's database for the domain
/// 3. the domain's SRV records
/// 4. what Meron knows about the provider receiving the domain's mail (its
///    MX), else the provider's own autoconfig, else Thunderbird's database
/// 5. that MX host itself, if it answers as a mail server
/// 6. the usual host names that answer: `imap.`, `mail.` and the bare domain
///
/// All are asked at once, and one is taken as soon as all before it have
/// failed. What is published (1 to 4) is checked only to correct its ports
/// and security (see [`mail_check`]), and never replaced by a server that
/// merely answers (5 and 6); only the provider's own autoconfig must answer,
/// as it may describe the provider's mailboxes rather than the domain's. Of the servers a file lists, those with
/// implicit TLS are tried first, whatever the provider's order (RFC 8314).
/// The provider's own servers never learn the
/// address: they're often only a spam filter in front of the real mailbox.
/// For the same reason only servers at the provider's own domain are taken
/// from its autoconfig, and a filter doesn't answer as an IMAP server anyway.
fn discover(email: &str, domain: &str) -> Option<DiscoveredMailSettings> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .ok()?;
    let found = runtime.block_on(discover_checked(email, domain));
    // Lookups that lost may still be waiting on the network.
    runtime.shutdown_background();
    found
}

async fn discover_checked(email: &str, domain: &str) -> Option<DiscoveredMailSettings> {
    let dns_name = ascii_domain(domain).unwrap_or_else(|| domain.to_string());
    let dns_name = dns_name.as_str();
    let resolver = Resolver::builder_tokio()
        .ok()
        .and_then(|builder| builder.build().ok());
    let resolver = resolver.as_ref();
    let mx = async {
        match resolver {
            Some(resolver) => lookup_mx(resolver, dns_name).await,
            None => Vec::new(),
        }
    }
    .boxed()
    .shared();
    let checks = Checks::default();
    let published = |lookup| published_settings(&checks, lookup).boxed();

    let encoded_email: String = form_urlencoded::byte_serialize(email.as_bytes()).collect();
    mail_check::first_ranked(vec![
        published(autoconfig_at(
            format!("https://autoconfig.{domain}/mail/config-v1.1.xml?emailaddress={encoded_email}"),
            email,
            "autoconfig",
        )),
        published(autoconfig_at(
            format!(
                "https://{domain}/.well-known/autoconfig/mail/config-v1.1.xml?emailaddress={encoded_email}"
            ),
            email,
            "autoconfig",
        )),
        published(ispdb(email, domain)),
        published(async { discover_srv(resolver?, email, dns_name).await }.boxed()),
        {
            let (mx, checks) = (mx.clone(), &checks);
            let published = &published;
            async move {
                let (provider, mx_host) = mx_provider(dns_name, mx.await)?;
                if let Some(known) = provider_mail_settings(email, &provider) {
                    return Some(known);
                }
                mail_check::first_ranked(vec![
                    // Taken only when its IMAP server answers: a provider
                    // that only filters the domain's mail may well publish
                    // servers for its own mailboxes.
                    async {
                        checked(&checks, provider_autoconfig(email, &provider, &mx_host).await?)
                            .await
                    }
                    .boxed(),
                    published(ispdb(email, &provider)),
                ])
                .await
            }
            .boxed()
        },
        {
            let (mx, checks) = (mx.clone(), &checks);
            async move {
                let host = preferred_mx_host(mx.await)?;
                let found = DiscoveredMailSettings {
                    imap_host: host.clone(),
                    imap_port: 993,
                    smtp_host: host,
                    smtp_port: 465,
                    username: email.to_string(),
                    source: "mx".to_string(),
                    ..Default::default()
                };
                checked(checks, found).await.map(unsure_without_smtp)
            }
            .boxed()
        },
        probe_usual_hosts(&checks, email, dns_name).boxed(),
    ])
    .await
}

/// What `lookup` finds, on the ports and security its servers answer on.
/// Settings a domain or its provider publishes are kept as they are when
/// their servers don't answer the check: a server with a self-signed
/// certificate doesn't, nor does any on a network that blocks mail ports.
async fn published_settings(
    checks: &Checks,
    lookup: BoxFuture<'_, Option<DiscoveredMailSettings>>,
) -> Option<DiscoveredMailSettings> {
    let settings = lookup.await?;
    Some(checked(checks, settings.clone()).await.unwrap_or(settings))
}

/// Settings that weren't published are a guess when their SMTP server
/// didn't answer, so the form shows the servers to correct.
fn unsure_without_smtp(mut settings: DiscoveredMailSettings) -> DiscoveredMailSettings {
    if settings.smtp_security.is_none() {
        settings.source = "guess".to_string();
    }
    settings
}

/// `settings` with the servers that answer, or None when no IMAP server
/// does. An SMTP server that doesn't answer is left as found: some networks
/// block mail submission but not IMAP.
async fn checked(
    checks: &Checks,
    mut settings: DiscoveredMailSettings,
) -> Option<DiscoveredMailSettings> {
    let imap_servers = servers_to_try(
        Protocol::Imap,
        std::iter::once((
            listed(
                &settings.imap_host,
                settings.imap_port,
                settings.imap_security,
            ),
            None,
        ))
        .chain(
            settings
                .imap_fallbacks
                .iter()
                .map(|(server, username)| (server.clone(), Some(username.as_str()))),
        )
        .collect(),
    );
    let smtp_servers = servers_to_try(
        Protocol::Smtp,
        std::iter::once(listed(
            &settings.smtp_host,
            settings.smtp_port,
            settings.smtp_security,
        ))
        .chain(settings.smtp_fallbacks.iter().cloned())
        .map(|server| (server, ()))
        .collect(),
    );
    fn servers<T>(servers: &[(Server, T)]) -> Vec<Server> {
        servers.iter().map(|(server, _)| server.clone()).collect()
    }
    let (imap_only, smtp_only) = (servers(&imap_servers), servers(&smtp_servers));
    let (imap, smtp) = futures::join!(
        checks.first_answering(Protocol::Imap, &imap_only),
        checks.first_answering(Protocol::Smtp, &smtp_only),
    );
    let imap = imap?;
    // A fallback that answers brings the username it asks for.
    let username = imap_servers
        .iter()
        .find(|(server, _)| *server == imap)
        .and_then(|(_, username)| username.map(str::to_string));
    if let Some(username) = username {
        settings.username = username;
    }
    (
        settings.imap_host,
        settings.imap_port,
        settings.imap_security,
    ) = with_security(imap);
    if let Some(smtp) = smtp {
        (
            settings.smtp_host,
            settings.smtp_port,
            settings.smtp_security,
        ) = with_security(smtp);
    }
    Some(settings)
}

fn with_security((host, port, security): Server) -> (String, u16, Option<Security>) {
    (host, port, Some(security))
}

/// A server as found, spoken to as its port usually is when that's unknown.
fn listed(host: &str, port: u16, security: Option<Security>) -> Server {
    (
        host.to_string(),
        port,
        security.unwrap_or_else(|| Security::for_port(port)),
    )
}

/// The `listed` servers in their order, then each on the other ports to try
/// for it (see [`mail_check::ports_to_try`]), with what came with the listed
/// server it stands for.
fn servers_to_try<T: Clone>(protocol: Protocol, listed: Vec<(Server, T)>) -> Vec<(Server, T)> {
    let tries: Vec<Vec<(Server, T)>> = listed
        .into_iter()
        .map(|((host, port, security), with)| {
            mail_check::ports_to_try(protocol, port, security)
                .into_iter()
                .map(|(port, security)| ((host.clone(), port, security), with.clone()))
                .collect()
        })
        .collect();
    // A server is first tried as listed, unless that is left out (SMTP on
    // port 25): ports_to_try then starts with another port.
    let as_listed = tries.iter().filter_map(|tries| tries.first().cloned());
    let others = tries.iter().flat_map(|tries| tries.iter().skip(1).cloned());
    let mut servers: Vec<(Server, T)> = Vec::new();
    for (server, with) in as_listed.chain(others) {
        if !servers.iter().any(|(tried, _)| *tried == server) {
            servers.push((server, with));
        }
    }
    servers
}

/// The usual host names that answer as mail servers, in the order
/// Thunderbird tries them, or None when no IMAP server answers.
async fn probe_usual_hosts(
    checks: &Checks,
    email: &str,
    domain: &str,
) -> Option<DiscoveredMailSettings> {
    let servers = |protocol: Protocol, prefix: &str| -> Vec<Server> {
        [
            format!("{prefix}.{domain}"),
            format!("mail.{domain}"),
            domain.to_string(),
        ]
        .into_iter()
        .flat_map(|host| {
            mail_check::standard_ports(protocol)
                .map(|(port, security)| (host.clone(), port, security))
        })
        .collect()
    };
    let (imap_servers, smtp_servers) = (
        servers(Protocol::Imap, "imap"),
        servers(Protocol::Smtp, "smtp"),
    );
    let (imap, smtp) = futures::join!(
        checks.first_answering(Protocol::Imap, &imap_servers),
        checks.first_answering(Protocol::Smtp, &smtp_servers),
    );
    let (imap_host, imap_port, imap_security) = imap?;
    let (smtp_host, smtp_port, smtp_security) = match smtp {
        Some((host, port, security)) => (host, port, Some(security)),
        None => (imap_host.clone(), 465, None),
    };
    Some(unsure_without_smtp(DiscoveredMailSettings {
        imap_host,
        imap_port,
        imap_security: Some(imap_security),
        smtp_host,
        smtp_port,
        smtp_security,
        username: email.to_string(),
        source: "probe".to_string(),
        ..Default::default()
    }))
}

fn autoconfig_at<'a>(
    url: String,
    email: &'a str,
    source: &'static str,
) -> BoxFuture<'a, Option<DiscoveredMailSettings>> {
    let email = email.to_string();
    async move {
        tokio::task::spawn_blocking(move || settings_from_autoconfig(&url, &email, source))
            .await
            .ok()?
    }
    .boxed()
}

/// Thunderbird's database of providers, which is asked only about the domain,
/// never the email address.
fn ispdb<'a>(email: &'a str, domain: &str) -> BoxFuture<'a, Option<DiscoveredMailSettings>> {
    autoconfig_at(
        format!("https://autoconfig.thunderbird.net/v1.1/{domain}"),
        email,
        "thunderbird",
    )
}

/// The autoconfig a mail provider serves for itself, asked without the
/// address, with only the servers at its own domain or its MX host: a file
/// pointing elsewhere says nothing about where this mailbox is.
fn provider_autoconfig<'a>(
    email: &'a str,
    provider: &str,
    mx_host: &str,
) -> BoxFuture<'a, Option<DiscoveredMailSettings>> {
    let lookup = autoconfig_at(
        format!("https://autoconfig.{provider}/mail/config-v1.1.xml"),
        email,
        "provider-autoconfig",
    );
    let (provider, mx_host) = (provider.to_string(), mx_host.to_string());
    async move {
        lookup.await?.retain_servers(|host| {
            host_belongs_to(host, &provider)
                || host.trim_end_matches('.').eq_ignore_ascii_case(&mx_host)
        })
    }
    .boxed()
}

/// Whether `host` is `domain` or one of its subdomains.
fn host_belongs_to(host: &str, domain: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host == domain || host.ends_with(&format!(".{domain}"))
}

impl DiscoveredMailSettings {
    /// These settings with only the servers `keep` accepts, or None when no
    /// IMAP or no SMTP server is left.
    fn retain_servers(mut self, keep: impl Fn(&str) -> bool) -> Option<Self> {
        let mut imap = std::iter::once((
            (self.imap_host, self.imap_port, self.imap_security),
            self.username,
        ))
        .chain(
            self.imap_fallbacks
                .into_iter()
                .map(|(server, username)| (with_security(server), username)),
        )
        .filter(|((host, _, _), _)| keep(host));
        let mut smtp = std::iter::once((self.smtp_host, self.smtp_port, self.smtp_security))
            .chain(self.smtp_fallbacks.into_iter().map(with_security))
            .filter(|(host, _, _)| keep(host));
        (
            (self.imap_host, self.imap_port, self.imap_security),
            self.username,
        ) = imap.next()?;
        (self.smtp_host, self.smtp_port, self.smtp_security) = smtp.next()?;
        // A first server of unknown security becomes a fallback spoken to
        // as its port usually is.
        let known = |(host, port, security): (String, u16, Option<Security>)| {
            (
                host,
                port,
                security.unwrap_or_else(|| Security::for_port(port)),
            )
        };
        self.imap_fallbacks = imap
            .map(|(server, username)| (known(server), username))
            .collect();
        self.smtp_fallbacks = smtp.map(known).collect();
        Some(self)
    }
}

fn settings_from_autoconfig(
    url: &str,
    email: &str,
    source: &str,
) -> Option<DiscoveredMailSettings> {
    let mut settings = parse_autoconfig(&fetch_autoconfig(url)?, email)?;
    settings.source = source.to_string();
    Some(settings)
}

fn fetch_autoconfig(url: &str) -> Option<String> {
    let mut resp = crate::proxy::agent()
        .ok()?
        .get(url)
        .header("User-Agent", "Meron-Mail-Autoconfig")
        .config()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(6)))
        .build()
        .call()
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.body_mut()
        .with_config()
        .limit(1 << 20)
        .read_to_string()
        .ok()
}

/// The most servers of each kind taken from an autoconfig file, each tried on
/// a few ports: enough for any provider, few enough to check at once.
const MAX_LISTED_SERVERS: usize = 4;

fn parse_autoconfig(xml: &str, email: &str) -> Option<DiscoveredMailSettings> {
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut path: Vec<String> = Vec::new();
    // Text of the innermost element so far: quick-xml splits it around
    // entity references, so it is applied when the element ends.
    let mut text = String::new();
    let mut display_name = String::new();
    let mut incoming: Vec<AutoconfigServer> = Vec::new();
    let mut outgoing: Vec<AutoconfigServer> = Vec::new();
    let mut current: Option<AutoconfigServer> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            // A truncated document is not a config: try the next source.
            Ok(Event::Eof) if !path.is_empty() => return None,
            Ok(Event::Eof) => break,
            Ok(Event::Start(e)) => {
                let name = e.name().as_ref().to_string();
                if (name == "incomingServer" || name == "outgoingServer")
                    && path == ["clientConfig", "emailProvider"]
                {
                    let mut server = AutoconfigServer::default();
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref() == "type" {
                            server.server_type = attr
                                .normalized_value(XmlVersion::Implicit1_0)
                                .ok()?
                                .to_string();
                        }
                    }
                    current = Some(server);
                }
                path.push(name);
                text.clear();
            }
            Ok(Event::Text(e)) => text.push_str(&e.into_inner()),
            Ok(Event::CData(e)) => text.push_str(&e.into_inner()),
            Ok(Event::GeneralRef(r)) => text.push_str(&crate::xml_ref::resolve(&r).ok()?),
            Ok(Event::End(e)) => {
                let value = std::mem::take(&mut text).trim().to_string();
                // Only direct children count: clientConfig/emailProvider/
                // displayName, and clientConfig/emailProvider/<server>/<field>.
                let depth = path.len();
                if !value.is_empty() && (depth == 3 || (depth == 4 && current.is_some())) {
                    match path.last().map(String::as_str) {
                        Some("displayName") if depth == 3 => display_name = value,
                        Some("hostname") => {
                            if let Some(server) = current.as_mut() {
                                server.hostname = value;
                            }
                        }
                        Some("port") => {
                            if let Some(server) = current.as_mut() {
                                // A bad port is a bad config: try the next source.
                                server.port = value.parse::<u16>().ok()?;
                            }
                        }
                        Some("socketType") => {
                            if let Some(server) = current.as_mut() {
                                server.socket_type = value;
                            }
                        }
                        Some("username") => {
                            if let Some(server) = current.as_mut() {
                                server.username = value;
                            }
                        }
                        _ => {}
                    }
                }
                if depth == 3 {
                    match e.name().as_ref() {
                        "incomingServer" => incoming.extend(current.take()),
                        "outgoingServer" => outgoing.extend(current.take()),
                        _ => {}
                    }
                }
                path.pop();
            }
            Ok(_) => {}
            Err(_) => return None,
        }
        buf.clear();
    }

    // The provider's order, implicit TLS first, then STARTTLS, then servers
    // it names no encryption for: those are often older files whose servers
    // do speak STARTTLS, which the check finds. Each comes with its username.
    let ranked = |servers: Vec<AutoconfigServer>, kind: &str, imap: bool| {
        let mut ranked: Vec<(String, u16, Option<Security>, String)> = servers
            .into_iter()
            .filter(|server| {
                server.server_type.eq_ignore_ascii_case(kind) && !server.hostname.is_empty()
            })
            .map(|server| {
                let port = port_for_autoconfig(server.port, &server.socket_type, imap);
                let security = security_for_socket_type(&server.socket_type);
                let username = expand_autoconfig_username(&server.username, email)
                    .unwrap_or_else(|| email.to_string());
                (server.hostname, port, security, username)
            })
            .collect();
        ranked.sort_by_key(|(_, _, security, _)| match security {
            Some(Security::Tls) => 0,
            Some(Security::Starttls) => 1,
            None => 2,
        });
        ranked
    };
    let fallback = |(host, port, security, username): (String, u16, Option<Security>, String)| {
        (
            (
                host,
                port,
                security.unwrap_or_else(|| Security::for_port(port)),
            ),
            username,
        )
    };
    let mut imap = ranked(incoming, "imap", true)
        .into_iter()
        .take(MAX_LISTED_SERVERS);
    let (imap_host, imap_port, imap_security, username) = imap.next()?;
    // SMTP signs in with the IMAP username: servers that ask for it first.
    let mut smtp = ranked(outgoing, "smtp", false);
    smtp.sort_by_key(|(_, _, _, smtp_username)| *smtp_username != username);
    let mut smtp = smtp.into_iter().take(MAX_LISTED_SERVERS);
    let (smtp_host, smtp_port, smtp_security, _) = smtp.next()?;
    Some(DiscoveredMailSettings {
        imap_host,
        imap_port,
        imap_security,
        smtp_host,
        smtp_port,
        smtp_security,
        imap_fallbacks: imap.map(fallback).collect(),
        smtp_fallbacks: smtp.map(|server| fallback(server).0).collect(),
        username,
        provider_name: display_name,
        ..Default::default()
    })
}

async fn discover_srv(
    resolver: &TokioResolver,
    email: &str,
    domain: &str,
) -> Option<DiscoveredMailSettings> {
    let (imaps, imap, submissions, submission) = futures::join!(
        lookup_srv(resolver, "imaps", domain),
        lookup_srv(resolver, "imap", domain),
        lookup_srv(resolver, "submissions", domain),
        lookup_srv(resolver, "submission", domain),
    );
    let mut imap = srv_servers(imaps, imap).into_iter();
    let mut smtp = srv_servers(submissions, submission).into_iter();
    let (imap_host, imap_port, imap_security) = imap.next()?;
    let (smtp_host, smtp_port, smtp_security) = smtp.next()?;
    Some(DiscoveredMailSettings {
        imap_host,
        imap_port,
        imap_security: Some(imap_security),
        smtp_host,
        smtp_port,
        smtp_security: Some(smtp_security),
        imap_fallbacks: imap.map(|server| (server, email.to_string())).collect(),
        smtp_fallbacks: smtp.collect(),
        username: email.to_string(),
        source: "srv".to_string(),
        ..Default::default()
    })
}

/// The servers of a service's implicit-TLS and STARTTLS records, the lower
/// priority first, implicit TLS when they're equal (RFC 6186 §3.4). Each
/// record is a target, port and priority.
fn srv_servers(
    tls: Option<(String, u16, u16)>,
    starttls: Option<(String, u16, u16)>,
) -> Vec<Server> {
    let mut servers: Vec<(u16, Server)> = tls
        .map(|(host, port, priority)| (priority, (host, port, Security::Tls)))
        .into_iter()
        .chain(starttls.map(|(host, port, priority)| (priority, (host, port, Security::Starttls))))
        .collect();
    // A stable sort: implicit TLS stays first on a tie.
    servers.sort_by_key(|(priority, _)| *priority);
    servers.into_iter().map(|(_, server)| server).collect()
}

/// A domain's MX hosts with their preference.
async fn lookup_mx(resolver: &TokioResolver, domain: &str) -> Vec<(u16, String)> {
    let lookup = tokio::time::timeout(
        Duration::from_secs(5),
        resolver.mx_lookup(format!("{domain}.")),
    )
    .await;
    let Ok(Ok(response)) = lookup else {
        return Vec::new();
    };
    response
        .answers()
        .iter()
        .filter_map(|record| match &record.data {
            RData::MX(mx) => Some((mx.preference, mx.exchange.to_ascii())),
            _ => None,
        })
        .collect()
}

/// A domain as DNS spells it, so bücher.de and xn--bcher-kva.de compare equal.
fn ascii_domain(domain: &str) -> Option<String> {
    match url::Host::parse(domain).ok()? {
        url::Host::Domain(domain) => Some(domain),
        _ => None,
    }
}

/// The MX host a domain prefers, or None for a domain that takes no mail
/// (a null MX, RFC 7505).
fn preferred_mx_host(mut hosts: Vec<(u16, String)>) -> Option<String> {
    hosts.sort_by_key(|(preference, _)| *preference);
    let (_, host) = hosts.into_iter().next()?;
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

/// The provider's domain behind a domain's MX hosts, with the preferred
/// host it comes from (mail.example.net gives example.net), or None when it
/// is the domain itself, which was asked already.
fn mx_provider(domain: &str, hosts: Vec<(u16, String)>) -> Option<(String, String)> {
    let host = preferred_mx_host(hosts)?;
    let provider = psl::domain_str(&host)?.to_string();
    (provider != domain).then_some((provider, host))
}

/// The best target of a service's SRV records, with its port and priority.
async fn lookup_srv(
    resolver: &TokioResolver,
    service: &str,
    domain: &str,
) -> Option<(String, u16, u16)> {
    let name = format!("_{service}._tcp.{domain}.");
    let response = tokio::time::timeout(Duration::from_secs(5), resolver.srv_lookup(name))
        .await
        .ok()?
        .ok()?;
    let mut records = response
        .answers()
        .iter()
        .filter_map(|record| match &record.data {
            RData::SRV(srv) => Some(srv),
            _ => None,
        })
        .collect::<Vec<_>>();
    records.sort_by(|a, b| {
        a.priority
            .cmp(&b.priority)
            .then_with(|| b.weight.cmp(&a.weight))
    });
    let best = records.first()?;
    let target = best.target.to_utf8().trim_end_matches('.').to_string();
    if target.is_empty() || target == "." {
        return None;
    }
    Some((target, best.port, best.priority))
}

/// The security an autoconfig `socketType` names, if it names one.
fn security_for_socket_type(socket_type: &str) -> Option<Security> {
    match socket_type.to_ascii_uppercase().as_str() {
        "SSL" | "TLS" => Some(Security::Tls),
        "STARTTLS" => Some(Security::Starttls),
        _ => None,
    }
}

fn port_for_autoconfig(port: u16, socket_type: &str, imap: bool) -> u16 {
    if port != 0 {
        return port;
    }
    match socket_type.to_ascii_uppercase().as_str() {
        "STARTTLS" => {
            if imap {
                143
            } else {
                587
            }
        }
        "PLAIN" => {
            if imap {
                143
            } else {
                25
            }
        }
        _ => {
            if imap {
                993
            } else {
                465
            }
        }
    }
}

fn expand_autoconfig_username(template: &str, email: &str) -> Option<String> {
    if template.is_empty() {
        return None;
    }
    let local = email
        .split_once('@')
        .map(|(local, _)| local)
        .unwrap_or(email);
    Some(
        template
            .replace("%EMAILADDRESS%", email)
            .replace("%EMAILLOCALPART%", local),
    )
}

pub(crate) fn app_password_hint(
    domain: &str,
    imap_host: &str,
) -> Option<(&'static str, &'static str)> {
    // An absolute name (imap.mail.me.com.) is the same host.
    let host = imap_host.trim_end_matches('.').to_ascii_lowercase();
    let contains = |needle: &str| host.contains(needle) || domain.contains(needle);
    // Match whole domains, so acme.com or home.com isn't taken for me.com.
    let within = |name: &str, suffix: &str| {
        name == suffix
            || name
                .strip_suffix(suffix)
                .is_some_and(|rest| rest.ends_with('.'))
    };
    let on = |suffix: &str| within(&host, suffix) || within(domain, suffix);
    if on("icloud.com") || on("me.com") || on("mac.com") {
        Some(("iCloud", "https://account.apple.com/account/manage"))
    } else if contains("fastmail") {
        Some((
            "Fastmail",
            "https://app.fastmail.com/settings/security/apppassword",
        ))
    } else if contains("yahoo") || contains("ymail") || contains("rocketmail") {
        Some((
            "Yahoo",
            "https://login.yahoo.com/account/security/app-passwords",
        ))
    } else if on("aol.com") {
        Some((
            "AOL",
            "https://login.aol.com/account/security/app-passwords",
        ))
    } else {
        None
    }
}

pub(crate) fn reorder_mobile_accounts(data_dir: &str, params: &Value) -> Result<Value, String> {
    let ids = req_str_array(params, "accounts")?;
    with_mobile_db(data_dir, |conn| {
        store::reorder_accounts(&conn, &ids).map_err(|err| err.to_string())?;
        Ok(json!({ "ok": true }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_password_hints_recognize_known_providers() {
        for (host, domain, provider) in [
            ("mail.me.com", "example.com", "iCloud"),
            ("imap.example.com", "icloud.com", "iCloud"),
            ("imap.fastmail.com", "example.com", "Fastmail"),
            ("imap.mail.yahoo.com", "example.com", "Yahoo"),
            ("imap.example.com", "ymail.com", "Yahoo"),
            ("imap.mail.me.com.", "example.com", "iCloud"),
            ("imap.aol.com", "example.com", "AOL"),
        ] {
            let (found, url) = app_password_hint(domain, host).unwrap();
            assert_eq!(found, provider, "{host} / {domain}");
            assert!(url.starts_with("https://"));
        }
        assert_eq!(app_password_hint("example.com", "imap.example.com"), None);
        for (host, domain) in [
            ("imap.acme.com", "acme.com"),
            ("imap.home.com", "home.com"),
            ("imap.tarmac.com", "tarmac.com"),
            ("imap.paol.com", "paol.com"),
        ] {
            assert_eq!(app_password_hint(domain, host), None, "{host} / {domain}");
        }
    }

    #[test]
    fn mx_leads_to_the_providers_domain() {
        let hosts = |list: &[(u16, &str)]| {
            list.iter()
                .map(|(preference, host)| (*preference, host.to_string()))
                .collect::<Vec<_>>()
        };
        for (domain, mx, provider) in [
            (
                "example.org",
                hosts(&[(20, "mail2.host.ch."), (10, "mail.host.ch.")]),
                "host.ch",
            ),
            (
                "example.org",
                hosts(&[(1, "ASPMX.L.GOOGLE.COM.")]),
                "google.com",
            ),
            (
                "example.co.uk",
                hosts(&[(0, "example-co-uk.mail.protection.outlook.com.")]),
                "outlook.com",
            ),
            (
                "example.org",
                hosts(&[(10, "mx.provider.co.uk.")]),
                "provider.co.uk",
            ),
        ] {
            let (found, _) = mx_provider(domain, mx).unwrap();
            assert_eq!(found, provider);
        }
        // The preferred host comes along, as DNS spells it.
        assert_eq!(
            mx_provider(
                "example.org",
                hosts(&[(20, "mx2.provider.net."), (10, "MX1.Provider.net.")])
            ),
            Some(("provider.net".to_string(), "mx1.provider.net".to_string()))
        );
        // Its own mail server: nothing new to ask.
        assert_eq!(
            mx_provider("example.org", hosts(&[(10, "mail.example.org.")])),
            None
        );
        assert_eq!(mx_provider("example.org", vec![]), None);
        // A null MX (RFC 7505): the domain takes no mail.
        assert_eq!(mx_provider("example.org", hosts(&[(0, ".")])), None);
        // An international domain, as typed and as DNS answers for it.
        let domain = ascii_domain("Bücher.de").unwrap();
        assert_eq!(domain, "xn--bcher-kva.de");
        assert_eq!(
            mx_provider(&domain, hosts(&[(10, "mail.xn--bcher-kva.de.")])),
            None
        );
        assert_eq!(ascii_domain("192.0.2.1"), None);
    }

    #[test]
    fn mx_providers_get_their_known_settings() {
        for (provider, imap_host, sign_in) in [
            ("google.com", "imap.gmail.com", Some(DiscoverySignIn::Gmail)),
            (
                "outlook.com",
                "outlook.office365.com",
                Some(DiscoverySignIn::Outlook),
            ),
            ("icloud.com", "imap.mail.me.com", None),
            ("messagingengine.com", "imap.fastmail.com", None),
            ("protonmail.ch", "127.0.0.1", None),
        ] {
            let settings = provider_mail_settings("alice@example.org", provider).unwrap();
            assert_eq!(settings.imap_host, imap_host);
            assert_eq!(settings.username, "alice@example.org");
            assert_eq!(settings.sign_in, sign_in);
        }
    }

    #[test]
    fn autoconfig_parser_expands_username_and_socket_defaults() {
        let xml = r#"<?xml version="1.0"?>
<clientConfig version="1.1">
  <emailProvider id="example.com">
    <displayName>Example Mail</displayName>
    <incomingServer type="imap">
      <hostname>mail.example.com</hostname>
      <socketType>STARTTLS</socketType>
      <username>%EMAILLOCALPART%</username>
    </incomingServer>
    <outgoingServer type="smtp">
      <hostname>smtp.example.com</hostname>
      <socketType>STARTTLS</socketType>
      <username>%EMAILADDRESS%</username>
    </outgoingServer>
  </emailProvider>
</clientConfig>"#;

        let settings = parse_autoconfig(xml, "alice@example.com").unwrap();
        assert_eq!(settings.provider_name, "Example Mail");
        assert_eq!(settings.imap_host, "mail.example.com");
        assert_eq!(settings.imap_port, 143);
        assert_eq!(settings.smtp_host, "smtp.example.com");
        assert_eq!(settings.smtp_port, 587);
        assert_eq!(settings.username, "alice");
        assert_eq!(settings.imap_security, Some(Security::Starttls));
        assert_eq!(settings.smtp_security, Some(Security::Starttls));
    }

    #[test]
    fn autoconfig_parser_resolves_entities() {
        let xml = r#"<clientConfig><emailProvider>
<displayName>Fish &amp; Chips &#x2709;</displayName>
<incomingServer type="imap"><hostname>imap.example.com</hostname><port>99&#51;</port><socketType>SSL</socketType><username>a&amp;b</username></incomingServer>
<outgoingServer type="smtp"><hostname>smtp.example.com</hostname><socketType>SSL</socketType></outgoingServer>
</emailProvider></clientConfig>"#;
        let settings = parse_autoconfig(xml, "alice@example.com").unwrap();
        assert_eq!(settings.provider_name, "Fish & Chips \u{2709}");
        assert_eq!(settings.imap_port, 993);
        assert_eq!(settings.username, "a&b");
    }

    #[test]
    fn autoconfig_parser_reads_cdata() {
        let xml = r#"<clientConfig><emailProvider>
<incomingServer type="imap"><hostname><![CDATA[imap.example.com]]></hostname><socketType>SSL</socketType><username><![CDATA[a&b]]></username></incomingServer>
<outgoingServer type="smtp"><hostname><![CDATA[smtp.example.com]]></hostname><socketType>SSL</socketType></outgoingServer>
</emailProvider></clientConfig>"#;
        let settings = parse_autoconfig(xml, "alice@example.com").unwrap();
        assert_eq!(settings.imap_host, "imap.example.com");
        assert_eq!(settings.smtp_host, "smtp.example.com");
        assert_eq!(settings.username, "a&b");
    }

    #[test]
    fn autoconfig_parser_rejects_truncated_or_misplaced_servers() {
        let servers = r#"<incomingServer type="imap"><hostname>imap.example.com</hostname></incomingServer><outgoingServer type="smtp"><hostname>smtp.example.com</hostname></outgoingServer>"#;
        let truncated = format!("<clientConfig><emailProvider>{servers}");
        assert!(parse_autoconfig(&truncated, "alice@example.com").is_none());
        let misplaced = format!("<clientConfig>{servers}</clientConfig>");
        assert!(parse_autoconfig(&misplaced, "alice@example.com").is_none());
        let other_root = format!("<html><emailProvider>{servers}</emailProvider></html>");
        assert!(parse_autoconfig(&other_root, "alice@example.com").is_none());
    }

    #[test]
    fn autoconfig_parser_ignores_nested_fields_and_rejects_bad_ports() {
        let nested = r#"<clientConfig><emailProvider>
<incomingServer type="imap"><hostname>imap.example.com</hostname><x-vendor><hostname>evil.example.net</hostname></x-vendor></incomingServer>
<outgoingServer type="smtp"><hostname>smtp.example.com</hostname></outgoingServer>
</emailProvider></clientConfig>"#;
        let settings = parse_autoconfig(nested, "alice@example.com").unwrap();
        assert_eq!(settings.imap_host, "imap.example.com");

        let bad_port = r#"<clientConfig><emailProvider>
<incomingServer type="imap"><hostname>imap.example.com</hostname><port>143x</port></incomingServer>
<outgoingServer type="smtp"><hostname>smtp.example.com</hostname></outgoingServer>
</emailProvider></clientConfig>"#;
        assert!(parse_autoconfig(bad_port, "alice@example.com").is_none());
    }

    #[test]
    fn autoconfig_parser_treats_zero_port_as_unset() {
        let xml = r#"<clientConfig><emailProvider>
<incomingServer type="imap"><hostname>imap.example.com</hostname><port>0</port><socketType>SSL</socketType></incomingServer>
<outgoingServer type="smtp"><hostname>smtp.example.com</hostname><port>0</port><socketType>STARTTLS</socketType></outgoingServer>
</emailProvider></clientConfig>"#;
        let settings = parse_autoconfig(xml, "alice@example.com").unwrap();
        assert_eq!(settings.imap_port, 993);
        assert_eq!(settings.smtp_port, 587);
    }

    #[test]
    fn autodiscover_reports_starttls_only_for_proton_bridge() {
        let bridge = autodiscover_account(&json!({ "email": "alice@proton.me" })).unwrap();
        assert_eq!(bridge["imap_security"], "starttls");
        assert_eq!(bridge["smtp_security"], "starttls");
        let gmail = autodiscover_account(&json!({ "email": "alice@gmail.com" })).unwrap();
        assert!(gmail.get("imap_security").is_none());
        assert!(gmail.get("smtp_security").is_none());
        assert_eq!(gmail["sign_in"], "gmail");
        assert!(bridge.get("sign_in").is_none());
        assert!(bridge.get("app_password_hint").is_none());
    }

    #[test]
    fn autodiscover_keeps_fallback_servers_internal() {
        let settings = DiscoveredMailSettings {
            imap_fallbacks: vec![(
                ("imap.example.org".into(), 993, Security::Tls),
                "user".into(),
            )],
            smtp_fallbacks: vec![("smtp.example.org".into(), 465, Security::Tls)],
            ..Default::default()
        };
        assert_eq!(
            json!(settings),
            json!({
                "imap_host": "", "imap_port": 0, "smtp_host": "", "smtp_port": 0,
                "username": "", "source": ""
            })
        );
    }

    #[tokio::test]
    async fn published_settings_stay_when_their_servers_dont_answer() {
        // A port nothing listens on, standing in for a server whose
        // certificate isn't trusted or a network that blocks mail ports.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let published = DiscoveredMailSettings {
            imap_host: "127.0.0.1".to_string(),
            imap_port: port,
            imap_security: Some(Security::Starttls),
            smtp_host: "127.0.0.1".to_string(),
            smtp_port: port,
            source: "autoconfig".to_string(),
            ..Default::default()
        };
        let lookup = {
            let published = published.clone();
            async move { Some(published) }.boxed()
        };
        let found = published_settings(&Checks::default(), lookup)
            .await
            .unwrap();
        assert_eq!(found.imap_port, port);
        assert_eq!(found.imap_security, Some(Security::Starttls));
        assert_eq!(found.source, "autoconfig");
        assert!(
            published_settings(&Checks::default(), async { None }.boxed())
                .await
                .is_none()
        );
    }

    #[test]
    fn servers_found_without_an_answering_smtp_server_are_a_guess() {
        let found = DiscoveredMailSettings {
            imap_security: Some(Security::Tls),
            source: "mx".to_string(),
            ..Default::default()
        };
        assert_eq!(unsure_without_smtp(found.clone()).source, "guess");
        let answered = DiscoveredMailSettings {
            smtp_security: Some(Security::Tls),
            ..found
        };
        assert_eq!(unsure_without_smtp(answered).source, "mx");
    }

    #[test]
    fn autoconfig_parser_requires_imap_and_smtp() {
        let xml = r#"<clientConfig><emailProvider><incomingServer type="imap"><hostname>imap.example.com</hostname></incomingServer></emailProvider></clientConfig>"#;
        assert!(parse_autoconfig(xml, "alice@example.com").is_none());
    }

    #[test]
    fn autoconfig_parser_keeps_every_server_implicit_tls_first_plain_last() {
        let xml = r#"<clientConfig><emailProvider>
  <incomingServer type="pop3"><hostname>pop.example.com</hostname><port>995</port><socketType>SSL</socketType></incomingServer>
  <incomingServer type="imap"><hostname>plain.example.com</hostname><port>143</port><socketType>plain</socketType></incomingServer>
  <incomingServer type="imap"><hostname>mail.example.com</hostname><port>143</port><socketType>STARTTLS</socketType><username>%EMAILLOCALPART%</username></incomingServer>
  <incomingServer type="imap"><hostname>imap.example.com</hostname><port>993</port><socketType>SSL</socketType><username>%EMAILADDRESS%</username></incomingServer>
  <outgoingServer type="smtp"><hostname>smtp.example.com</hostname><port>587</port><socketType>STARTTLS</socketType></outgoingServer>
</emailProvider></clientConfig>"#;
        let settings = parse_autoconfig(xml, "alice@example.com").unwrap();
        assert_eq!(
            (
                settings.imap_host.as_str(),
                settings.imap_port,
                settings.imap_security
            ),
            ("imap.example.com", 993, Some(Security::Tls))
        );
        // Each server comes with its own username.
        assert_eq!(settings.username, "alice@example.com");
        assert_eq!(
            settings.imap_fallbacks,
            [
                (
                    ("mail.example.com".to_string(), 143, Security::Starttls),
                    "alice".to_string()
                ),
                (
                    ("plain.example.com".to_string(), 143, Security::Starttls),
                    "alice@example.com".to_string()
                ),
            ]
        );
        assert_eq!(settings.smtp_security, Some(Security::Starttls));
        assert!(settings.smtp_fallbacks.is_empty());

        // Plain servers alone are still used, with the security the check
        // finds; an encrypted IMAP server isn't lost to a plain SMTP one.
        let only_plain = xml.replace("STARTTLS", "plain").replace("SSL", "plain");
        let settings = parse_autoconfig(&only_plain, "alice@example.com").unwrap();
        assert_eq!(
            (settings.imap_host.as_str(), settings.imap_security),
            ("plain.example.com", None)
        );
        let plain_smtp = xml.replace(
            "<port>587</port><socketType>STARTTLS",
            "<port>25</port><socketType>plain",
        );
        let settings = parse_autoconfig(&plain_smtp, "alice@example.com").unwrap();
        assert_eq!(settings.imap_host, "imap.example.com");
        assert_eq!((settings.smtp_port, settings.smtp_security), (25, None));
    }

    #[test]
    fn autoconfig_parser_prefers_smtp_servers_taking_the_imap_username_and_caps_servers() {
        let imap = |n: usize| {
            format!(
                r#"<incomingServer type="imap"><hostname>imap{n}.example.com</hostname><port>993</port><socketType>SSL</socketType><username>%EMAILLOCALPART%</username></incomingServer>"#
            )
        };
        let xml = format!(
            r#"<clientConfig><emailProvider>{}
  <outgoingServer type="smtp"><hostname>smtps.example.com</hostname><port>465</port><socketType>SSL</socketType><username>%EMAILADDRESS%</username></outgoingServer>
  <outgoingServer type="smtp"><hostname>smtp.example.com</hostname><port>587</port><socketType>STARTTLS</socketType><username>%EMAILLOCALPART%</username></outgoingServer>
</emailProvider></clientConfig>"#,
            (0..10).map(imap).collect::<String>()
        );
        let settings = parse_autoconfig(&xml, "alice@example.com").unwrap();
        assert_eq!(settings.username, "alice");
        assert_eq!(
            (settings.smtp_host.as_str(), settings.smtp_fallbacks.len()),
            ("smtp.example.com", 1)
        );
        assert_eq!(settings.imap_fallbacks.len(), MAX_LISTED_SERVERS - 1);
    }

    #[test]
    fn provider_autoconfig_keeps_only_the_providers_servers() {
        assert!(host_belongs_to("mail.provider.net", "provider.net"));
        assert!(host_belongs_to("Provider.net.", "provider.net"));
        assert!(!host_belongs_to("evilprovider.net", "provider.net"));
        assert!(!host_belongs_to("provider.net.example.org", "provider.net"));

        let server = |host: &str, port, security| (host.to_string(), port, security);
        let settings = DiscoveredMailSettings {
            imap_host: "imap.elsewhere.org".to_string(),
            imap_port: 993,
            imap_security: Some(Security::Tls),
            imap_fallbacks: vec![(
                server("imap.provider.net", 143, Security::Starttls),
                "alice".to_string(),
            )],
            smtp_host: "mx1.filter.com".to_string(),
            smtp_port: 465,
            smtp_security: Some(Security::Tls),
            username: "alice@example.com".to_string(),
            ..Default::default()
        };
        let keep = |host: &str| host_belongs_to(host, "provider.net") || host == "mx1.filter.com";
        let kept = settings.clone().retain_servers(keep).unwrap();
        assert_eq!(
            (kept.imap_host.as_str(), kept.imap_port, kept.imap_security),
            ("imap.provider.net", 143, Some(Security::Starttls))
        );
        // The server taken brings its username.
        assert_eq!(kept.username, "alice");
        assert!(kept.imap_fallbacks.is_empty());
        assert_eq!(kept.smtp_host, "mx1.filter.com");
        assert!(
            settings
                .retain_servers(|host| host_belongs_to(host, "provider.net"))
                .is_none()
        );
    }

    #[test]
    fn srv_records_keep_both_by_priority_then_implicit_tls() {
        let target = |host: &str, port, priority| Some((host.to_string(), port, priority));
        let server = |host: &str, port, security| (host.to_string(), port, security);
        assert_eq!(
            srv_servers(
                target("a.example.net", 993, 10),
                target("b.example.net", 143, 10)
            ),
            [
                server("a.example.net", 993, Security::Tls),
                server("b.example.net", 143, Security::Starttls)
            ]
        );
        assert_eq!(
            srv_servers(
                target("a.example.net", 993, 20),
                target("b.example.net", 143, 10)
            ),
            [
                server("b.example.net", 143, Security::Starttls),
                server("a.example.net", 993, Security::Tls)
            ]
        );
        assert_eq!(
            srv_servers(None, target("b.example.net", 587, 0)),
            [server("b.example.net", 587, Security::Starttls)]
        );
        assert!(srv_servers(None, None).is_empty());
    }

    #[test]
    fn servers_to_try_cover_every_port_and_keep_listed_usernames() {
        let server = |host: &str, port, security| (host.to_string(), port, security);
        let tried = servers_to_try(
            Protocol::Imap,
            vec![
                (server("imap.example.com", 993, Security::Tls), None),
                (
                    server("imap.example.com", 143, Security::Starttls),
                    Some("alice"),
                ),
                (server("mail.example.com", 10143, Security::Tls), Some("al")),
            ],
        );
        assert_eq!(
            tried,
            [
                // What is listed comes first, each with its username.
                (server("imap.example.com", 993, Security::Tls), None),
                (
                    server("imap.example.com", 143, Security::Starttls),
                    Some("alice")
                ),
                (server("mail.example.com", 10143, Security::Tls), Some("al")),
                // Then the other TLS mode and the standard ports.
                (server("imap.example.com", 993, Security::Starttls), None),
                (
                    server("imap.example.com", 143, Security::Tls),
                    Some("alice")
                ),
                (
                    server("mail.example.com", 10143, Security::Starttls),
                    Some("al")
                ),
                (server("mail.example.com", 993, Security::Tls), Some("al")),
                (
                    server("mail.example.com", 143, Security::Starttls),
                    Some("al")
                ),
            ]
        );
        // Port 25 isn't tried for submission, on a fallback either.
        let tried = servers_to_try(
            Protocol::Smtp,
            vec![
                (server("smtp.example.com", 465, Security::Tls), ()),
                (server("relay.example.com", 25, Security::Starttls), ()),
            ],
        );
        assert!(tried.iter().all(|((_, port, _), _)| *port != 25));
        assert!(tried.contains(&(server("relay.example.com", 587, Security::Starttls), ())));
    }
}

pub(crate) fn suggest_mobile_contacts(data_dir: &str, params: &Value) -> Result<Value, String> {
    let mut account = opt_str(params, "account");
    if account.is_empty() {
        account = opt_str(params, "account_id");
    }
    if account.is_empty() {
        account = opt_str(params, "id");
    }
    let query = opt_str(params, "query");
    let limit = opt_u32(params, "limit").unwrap_or(8);
    let sort = store::ContactSort::parse(&opt_str(params, "sort"));
    let directory = params
        .get("directory")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    // Only addresses no address book holds ("Only in your mail"), or for
    // autocomplete, which collected addresses it offers (`from`).
    let source = store::ContactSource::from_params(
        params
            .get("unsaved")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        params.get("from").and_then(Value::as_str).unwrap_or(""),
    );
    with_mobile_db(data_dir, |conn| {
        let contacts =
            store::list_contacts_in(&conn, &account, &query, limit, sort, directory, source)
                .map_err(|err| err.to_string())?;
        Ok(json!(store::ContactList { contacts }))
    })
}

pub(crate) fn set_mobile_account_name(data_dir: &str, params: &Value) -> Result<Value, String> {
    let id = req_account_pref_id(params)?;
    let name = opt_str(params, "name");
    with_mobile_db(data_dir, |conn| {
        conn.execute(
            "UPDATE accounts SET display_name = ?1, updated_at = strftime('%s', 'now') WHERE id = ?2",
            rusqlite::params![name, id],
        )
        .map_err(|err| err.to_string())?;
        Ok(json!({ "ok": true }))
    })
}

pub(crate) fn set_mobile_account_sender_name(
    data_dir: &str,
    params: &Value,
) -> Result<Value, String> {
    let id = req_account_pref_id(params)?;
    let name = opt_str(params, "name");
    with_mobile_db(data_dir, |conn| {
        conn.execute(
            "UPDATE accounts SET sender_name = ?1, updated_at = strftime('%s', 'now') WHERE id = ?2",
            rusqlite::params![name, id],
        )
        .map_err(|err| err.to_string())?;
        Ok(json!({ "ok": true }))
    })
}

pub(crate) fn set_mobile_account_avatar(data_dir: &str, params: &Value) -> Result<Value, String> {
    let id = req_account_pref_id(params)?;
    let avatar_url = opt_str(params, "avatar_url");
    with_mobile_db(data_dir, |conn| {
        conn.execute(
            "UPDATE accounts SET avatar_url = ?1, updated_at = strftime('%s', 'now') WHERE id = ?2",
            rusqlite::params![avatar_url, id],
        )
        .map_err(|err| err.to_string())?;
        Ok(json!({ "ok": true }))
    })
}

pub(crate) fn set_mobile_account_chat_wallpaper(
    data_dir: &str,
    params: &Value,
) -> Result<Value, String> {
    let id = req_account_pref_id(params)?;
    let wallpaper = match params.get("wallpaper") {
        Some(Value::Null) | None => None,
        Some(value) => {
            let obj = value
                .as_object()
                .ok_or_else(|| "wallpaper must be an object".to_string())?;
            match obj.get("kind").and_then(Value::as_str).unwrap_or_default() {
                "preset" => {
                    let preset_id = obj
                        .get("presetId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim();
                    if preset_id.is_empty() {
                        return Err("preset wallpaper requires presetId".to_string());
                    }
                    Some(json!({ "kind": "preset", "presetId": preset_id }))
                }
                "custom" => {
                    let url = obj
                        .get("url")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim();
                    if !url.starts_with("/media/wallpapers/") {
                        return Err("custom wallpaper URL must be a Meron wallpaper".to_string());
                    }
                    Some(json!({ "kind": "custom", "url": url }))
                }
                _ => return Err("unknown wallpaper kind".to_string()),
            }
        }
    };
    with_mobile_db(data_dir, |conn| {
        store::set_account_pref_json(&conn, &id, "chat_wallpaper", wallpaper)
            .map_err(|err| err.to_string())?;
        Ok(json!({ "ok": true }))
    })
}

/// Mobile `account.setColor`. A null or empty `color` clears it.
pub(crate) fn set_mobile_account_color(data_dir: &str, params: &Value) -> Result<Value, String> {
    let id = req_account_pref_id(params)?;
    let color = params.get("color").and_then(Value::as_str);
    with_mobile_db(data_dir, |conn| {
        store::set_account_color(&conn, &id, color).map_err(|err| err.to_string())?;
        Ok(json!({ "ok": true }))
    })
}

/// Mobile `account.setSignature`. A null `signature` clears the override so the
/// account follows the app-wide signature again. This build knows one signature
/// per account, so what it sends lands on the default and the others are kept.
pub(crate) fn set_mobile_account_signature(
    data_dir: &str,
    params: &Value,
) -> Result<Value, String> {
    let id = req_account_pref_id(params)?;
    let signature = params.get("signature");
    with_mobile_db(data_dir, |conn| {
        store::set_account_signature(&conn, &id, signature)?;
        Ok(json!({ "ok": true }))
    })
}

pub(crate) fn set_mobile_account_images(data_dir: &str, params: &Value) -> Result<Value, String> {
    let id = req_account_pref_id(params)?;
    let enabled = req_bool(params, "enabled")?;
    with_mobile_db(data_dir, |conn| {
        store::set_load_remote_images(&conn, &id, enabled).map_err(|err| err.to_string())?;
        Ok(json!({ "ok": true }))
    })
}

pub(crate) fn set_mobile_account_bool_pref(
    data_dir: &str,
    params: &Value,
    key: &str,
) -> Result<Value, String> {
    let id = req_account_pref_id(params)?;
    let enabled = req_bool(params, "enabled")?;
    with_mobile_db(data_dir, |conn| {
        store::set_account_pref(&conn, &id, key, enabled).map_err(|err| err.to_string())?;
        Ok(json!({ "ok": true }))
    })
}

pub(crate) fn set_mobile_account_save_sent_copy(
    data_dir: &str,
    params: &Value,
) -> Result<Value, String> {
    let id = req_account_pref_id(params)?;
    let value = match params.get("value") {
        Some(Value::Bool(enabled)) => Some(json!(enabled)),
        Some(Value::Null) | None => None,
        _ => return Err("value must be true, false, or null".to_string()),
    };
    with_mobile_db(data_dir, |conn| {
        store::set_account_pref_json(&conn, &id, "save_sent_copy", value)
            .map_err(|err| err.to_string())?;
        Ok(json!({ "ok": true }))
    })
}

pub(crate) fn set_mobile_account_invite_calendar(
    data_dir: &str,
    params: &Value,
) -> Result<Value, String> {
    let id = req_account_pref_id(params)?;
    let value = store::invite_calendar_value(params)?;
    with_mobile_db(data_dir, |conn| {
        store::set_account_pref_json(&conn, &id, "invite_calendar", value)
            .map_err(|err| err.to_string())?;
        Ok(json!({ "ok": true }))
    })
}

pub(crate) fn set_mobile_account_rss_sync_interval(
    data_dir: &str,
    params: &Value,
) -> Result<Value, String> {
    let id = req_account_pref_id(params)?;
    let minutes = params
        .get("minutes")
        .and_then(Value::as_u64)
        .unwrap_or(60)
        .clamp(5, 1440);
    with_mobile_db(data_dir, |conn| {
        store::set_account_pref_u64(&conn, &id, "rss_sync_interval_minutes", minutes)
            .map_err(|err| err.to_string())?;
        Ok(json!({ "ok": true, "minutes": minutes }))
    })
}

pub(crate) fn set_mobile_account_rss_retention(
    data_dir: &str,
    params: &Value,
) -> Result<Value, String> {
    let id = req_account_pref_id(params)?;
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .min(u64::from(u32::MAX)) as u32;
    with_mobile_db(data_dir, |conn| {
        let removed =
            rss::set_account_retention(&conn, &id, limit).map_err(|err| format!("{err:#}"))?;
        Ok(json!({ "ok": true, "limit": limit, "removed": removed }))
    })
}

pub(crate) fn set_mobile_account_aliases(data_dir: &str, params: &Value) -> Result<Value, String> {
    let id = req_account_pref_id(params)?;
    let aliases: Vec<store::Alias> = params
        .get("aliases")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|_| "aliases must be an array".to_string())?
        .unwrap_or_default();
    with_mobile_db(data_dir, |conn| {
        let gone =
            store::replace_account_aliases(&conn, &id, aliases).map_err(|err| err.to_string())?;
        for key in gone {
            let _ = store::delete_secret(&conn, &key);
        }
        let count = store::account_aliases(&conn, &id)
            .map_err(|err| err.to_string())?
            .len();
        Ok(json!({ "ok": true, "aliases": count }))
    })
}

pub(crate) fn set_mobile_account_proxy(data_dir: &str, params: &Value) -> Result<Value, String> {
    let id = req_account_pref_id(params)?;
    let choice = crate::proxy::ProxyChoice::from_json(params.get("proxy").unwrap_or(&Value::Null));
    let result = with_mobile_db(data_dir, |conn| {
        store::set_account_proxy(&conn, &id, &choice).map_err(|err| err.to_string())?;
        Ok(json!({ "ok": true, "proxy": choice.to_json() }))
    });
    if result.is_ok() {
        crate::ffi::evict_engine_account(&id);
    }
    result
}

/// Store certificate pins the user accepted for an account that already exists.
/// The desktop sidecar has the same call; on mobile it is the only way a pin is
/// ever set, since the failure surfaces on a sync rather than at save time.
/// Omitting a key leaves that server's pin alone; an explicit null clears it.
pub(crate) fn set_mobile_account_cert_pin(data_dir: &str, params: &Value) -> Result<Value, String> {
    let id = req_account_pref_id(params)?;
    let result = with_mobile_db(data_dir, |conn| {
        let stored = store::load_accounts(&conn)
            .map_err(|err| err.to_string())?
            .into_iter()
            .find(|(account, _)| account == &id)
            .map(|(_, creds)| creds);
        let cert_pin = match params.get("cert_pin") {
            Some(_) => pin_param(params, "cert_pin"),
            None => stored.as_ref().and_then(|creds| creds.cert_pin.clone()),
        };
        let smtp_cert_pin = match params.get("smtp_cert_pin") {
            Some(_) => pin_param(params, "smtp_cert_pin"),
            None => stored
                .as_ref()
                .and_then(|creds| creds.smtp_cert_pin.clone()),
        };
        store::set_account_cert_pins(&conn, &id, cert_pin.as_deref(), smtp_cert_pin.as_deref())
            .map_err(|err| err.to_string())?;
        Ok(json!({ "ok": true }))
    });
    if result.is_ok() {
        crate::ffi::evict_engine_account(&id);
    }
    result
}

/// The app-wide proxy. Mobile keeps most preferences on the platform side, but
/// this one has to live in the core store: the socket layer reads it, including
/// from background syncs that never touch the UI process state.
pub(crate) fn get_mobile_proxy(data_dir: &str) -> Result<Value, String> {
    with_mobile_db(data_dir, |conn| {
        let stored = store::settings_get(&conn, &[crate::proxy::SETTING_KEY.to_string()])
            .map_err(|err| err.to_string())?;
        Ok(json!({ "proxy": stored[crate::proxy::SETTING_KEY] }))
    })
}

pub(crate) fn set_mobile_proxy(data_dir: &str, params: &Value) -> Result<Value, String> {
    let value = params.get("proxy").cloned().unwrap_or(Value::Null);
    with_mobile_db(data_dir, |conn| {
        store::setting_set(&conn, crate::proxy::SETTING_KEY, &value)
            .map_err(|err| err.to_string())?;
        // Republish immediately: a live Engine (foreground session) would
        // otherwise keep using the proxy it loaded when it was built.
        crate::proxy::set_global(crate::proxy::parse_global(&value));
        Ok(json!({ "ok": true }))
    })
}

/// Fetch the certificate a mail server presents so the account UI can show it
/// and offer to pin it. The desktop sidecar has the same call in `main.rs`;
/// both exist because a self-signed local bridge is unreachable without a pin.
/// A certificate pin parameter: hex, normalized, with blank treated as absent.
fn pin_param(params: &Value, key: &str) -> Option<String> {
    Some(opt_str(params, key).to_ascii_lowercase()).filter(|pin| !pin.is_empty())
}

pub(crate) fn probe_mobile_cert(params: &Value) -> Result<Value, String> {
    let host = req_str(params, "host")?;
    let port = req_u16(params, "port").unwrap_or(993);
    let protocol = opt_str(params, "protocol");
    let starttls = params
        .get("starttls")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let proxy = crate::proxy::ProxyChoice::from_json(params.get("proxy").unwrap_or(&Value::Null));
    let info = crate::ffi::engine_block_on(async move {
        crate::tls::probe(&host, port, &protocol, starttls, proxy.resolve().as_ref()).await
    })?;
    Ok(json!(crate::tls::CertificateProbe { certificate: info }))
}

pub(crate) fn add_mobile_password_account(data_dir: &str, params: &Value) -> Result<Value, String> {
    let email = req_str(params, "email")?;
    if !email.contains('@') {
        return Err("invalid email".to_string());
    }
    let imap_host = req_str(params, "imap_host")?;
    let smtp_host = req_str(params, "smtp_host")?;
    if imap_host.trim().is_empty() || smtp_host.trim().is_empty() {
        return Err("server required".to_string());
    }
    let username = req_str(params, "username")?;
    if username.trim().is_empty() {
        return Err("username required".to_string());
    }

    let imap_port = req_u16(params, "imap_port").unwrap_or(993);
    let smtp_port = req_u16(params, "smtp_port").unwrap_or(465);
    // Older clients send one `tls` switch and rely on the port to distinguish
    // implicit TLS from STARTTLS. Newer clients can choose each transport mode
    // explicitly; keep the inferred values as a backwards-compatible fallback.
    let tls = params.get("tls").and_then(Value::as_bool).unwrap_or(true);
    let (imap_tls, imap_starttls) =
        explicit_or_inferred_tls_mode(params, "imap_tls", "starttls", Some("tls"), tls, imap_port);
    let (smtp_tls, smtp_starttls) =
        explicit_or_inferred_tls_mode(params, "smtp_tls", "smtp_starttls", None, tls, smtp_port);
    let id = account_id(&email);
    let password = opt_str(params, "password");
    let creds = Creds {
        host: imap_host,
        port: imap_port,
        user: username,
        password,
        tls: imap_tls,
        starttls: imap_starttls,
        smtp_host,
        smtp_port,
        smtp_tls,
        smtp_starttls,
        auth_type: "password".to_string(),
        access_token: None,
        refresh_token: None,
        token_expires_at: 0,
        oauth_client_id: String::new(),
        oauth_client_secret: String::new(),
        oauth_token_url: String::new(),
        oauth_scope: String::new(),
        proxy: crate::proxy::ProxyChoice::from_json(params.get("proxy").unwrap_or(&Value::Null)),
        cert_pin: pin_param(params, "cert_pin"),
        smtp_cert_pin: pin_param(params, "smtp_cert_pin"),
        rejected_grant: None,
    };
    let meta = AccountMeta {
        engine: "mail".to_string(),
        provider: "custom".to_string(),
        email: email.clone(),
        display_name: opt_str(params, "display_name"),
        avatar_url: String::new(),
        sender_name: opt_str(params, "sender_name"),
    };
    // Reconnecting re-runs this call with the setup form's fields; anything the
    // form does not carry (the account's proxy, accepted certificates) is kept
    // from the stored account rather than reset. See [`OmittedSettings`].
    let omitted = crate::imap::OmittedSettings {
        proxy: params.get("proxy").is_none(),
        cert_pin: params.get("cert_pin").is_none(),
        smtp_cert_pin: params.get("smtp_cert_pin").is_none(),
        password: params.get("password").is_none(),
    };

    // Returns whether the account is stored.
    let carry_stored = |conn: &rusqlite::Connection, creds: &mut Creds| -> Result<bool, String> {
        let Some(mut stored) = store::load_account(conn, &id).map_err(|err| err.to_string())?
        else {
            return Ok(false);
        };
        // The password is held in the secret store, not the account row.
        if omitted.password {
            load_mobile_secret(conn, &id).apply_to(&mut stored);
        }
        creds.carry_over(&stored, omitted);
        Ok(true)
    };

    let (mut creds, existed) = with_mobile_db(data_dir, |conn| {
        let mut creds = creds.clone();
        let existed = carry_stored(&conn, &mut creds)?;
        Ok((creds, existed))
    })?;
    // Checked as on desktop, outside the database so a slow server doesn't
    // hold it.
    if params
        .get("validate")
        .and_then(Value::as_bool)
        .unwrap_or(true)
    {
        creds = crate::ffi::engine_block_on(async move {
            crate::imap::check_new_account(&mut creds).await?;
            Ok(creds)
        })?;
    }
    let result = with_mobile_db(data_dir, |conn| {
        // The check can take a while: keep what changed in the account
        // meanwhile, and don't bring back one that was removed.
        if !carry_stored(&conn, &mut creds)? && existed {
            return Err("the account was removed while it was being saved".to_string());
        }
        store::upsert_account(&conn, &id, &meta, &creds).map_err(|err| err.to_string())?;
        store_mobile_secret(&conn, &id, &creds)?;
        let mut account = store::list_accounts(&conn)
            .map_err(|err| err.to_string())?
            .into_iter()
            .find(|account| account.get("id").and_then(Value::as_str) == Some(id.as_str()))
            .ok_or_else(|| "account not found after save".to_string())?;
        if let Some(obj) = account.as_object_mut() {
            obj.insert(
                "needs_reconnect".to_string(),
                json!(account_needs_reconnect(&creds)),
            );
        }
        Ok(json!({ "account": account }))
    })?;
    crate::ffi::evict_engine_account(&id);
    Ok(result)
}

pub(crate) fn explicit_or_inferred_tls_mode(
    params: &Value,
    tls_key: &str,
    starttls_key: &str,
    tls_alias: Option<&str>,
    legacy_tls: bool,
    port: u16,
) -> (bool, bool) {
    let primary_tls = params.get(tls_key).and_then(Value::as_bool);
    let alias_tls = tls_alias
        .and_then(|key| params.get(key))
        .and_then(Value::as_bool);
    let explicit_starttls = params.get(starttls_key).and_then(Value::as_bool);
    // The legacy alias becomes an explicit partner only when the STARTTLS key
    // is present too; by itself it must retain the old port-inference behavior.
    let explicit_tls = primary_tls.or_else(|| explicit_starttls.and(alias_tls));
    // A lone false STARTTLS flag does not identify the intended alternative;
    // retain legacy port inference unless its paired TLS flag is also present.
    if explicit_tls.is_none() && explicit_starttls != Some(true) {
        return tls_mode(legacy_tls, port);
    }
    let starttls = explicit_starttls.unwrap_or(false);
    let tls = explicit_tls.unwrap_or(legacy_tls);
    (tls && !starttls, starttls)
}
