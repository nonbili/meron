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
