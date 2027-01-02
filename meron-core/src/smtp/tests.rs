use super::{
    as_smtp_cert_error, bare_addr, bare_id, build_message, build_rule_forward, is_rule_forward,
    normalize_recipients, parse_addrs, split_name_addr,
};

#[test]
fn recipients_normalize_to_bare_addresses() {
    assert_eq!(
        normalize_recipients("Ann <ann@example.com>; bob@example.org, ANN@example.com").unwrap(),
        "ann@example.com, bob@example.org"
    );
    assert_eq!(normalize_recipients("  ").unwrap(), "");
    assert!(normalize_recipients("not an address").is_err());
}

#[test]
fn a_rule_forward_of_encrypted_mail_says_nothing_of_its_text() {
    use crate::openpgp::{keyring, keys, outgoing};
    let secret = keys::generate(&["fwd-test@example.com".to_string()]).unwrap();
    let public = secret.to_public_key();
    let plain = "From: carol@example.net\r\n\
            To: fwd-test@example.com\r\n\
            Subject: Secret plans\r\n\
            Content-Type: text/plain; charset=utf-8\r\n\
            \r\n\
            The vault code is 4711.\r\n";
    let encrypted = outgoing::wrap(plain.as_bytes(), &[&public], &secret, "").unwrap();
    // Keys that could read it are in effect, as they are in the app.
    keyring::replace(keyring::Keyring {
        own: vec![keyring::own_key("fwd-test", secret, true)],
        ..Default::default()
    });
    let raw =
        build_rule_forward("", "fwd-test@example.com", "dan@example.org", &encrypted).unwrap();
    let text = String::from_utf8_lossy(&raw);
    // Words, as random boundaries and ciphertext can hold any digits.
    assert!(!text.contains("vault code"), "{text}");
    assert!(text.contains("-----BEGIN PGP MESSAGE-----"), "{text}");
}

#[test]
fn a_rule_forward_carries_the_original_and_says_what_it_is() {
    let original = "From: Carol Example <carol@example.net>\r\n\
            To: me@example.com\r\n\
            Date: Mon, 2 Nov 2026 09:00:00 +0000\r\n\
            Subject: Lunch \u{e9}\r\n\
            Message-ID: <lunch@example.net>\r\n\
            Content-Type: text/plain; charset=utf-8\r\n\
            Content-Transfer-Encoding: 8bit\r\n\
            \r\n\
            Noon at the caf\u{e9}?\r\n";
    let raw = build_rule_forward(
        "Me",
        "me@example.com",
        "dan@example.org",
        original.as_bytes(),
    )
    .unwrap();
    assert!(is_rule_forward(&raw));
    assert!(!is_rule_forward(original.as_bytes()));
    let text = String::from_utf8(raw.clone()).unwrap();
    assert!(text.contains("Content-Type: message/rfc822"), "{text}");
    assert!(text.contains("Content-Transfer-Encoding: 8bit"), "{text}");
    // The original goes in whole, as it was.
    assert!(text.contains(original), "{text}");

    assert!(text.contains("From: \"Me\" <me@example.com>\r\n"), "{text}");
    assert!(text.contains("To: <dan@example.org>\r\n"), "{text}");
    assert!(text.contains("@example.com>\r\n"), "{text}");
    let parsed = crate::parse::parse_message(&raw, None);
    assert_eq!(parsed.subject, "Fwd: Lunch \u{e9}");
    assert_eq!(parsed.from_addr, "me@example.com");
    assert_eq!(parsed.to, "dan@example.org");
    assert!(
        parsed
            .body
            .contains("---------- Forwarded message ---------")
    );
    assert!(
        parsed
            .body
            .contains("From: Carol Example <carol@example.net>")
    );
    assert!(parsed.body.contains("Noon at the caf\u{e9}?"));
}

/// A send and a sync fail the same way inside rustls; only the marker tells
/// the UI which server to show and which pin to write. Without the re-tag a
/// refused submission server would pin the IMAP server instead.
#[test]
fn certificate_failures_from_submission_carry_the_smtp_marker() {
    let refused = crate::tls::UntrustedCertificate::from_io(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        rustls::Error::InvalidCertificate(rustls::CertificateError::Other(rustls::OtherError(
            std::sync::Arc::new(std::io::Error::other("CaUsedAsEndEntity")),
        ))),
    ));
    let tagged = as_smtp_cert_error(refused);
    assert!(super::is_cert_failure(&tagged));
    let tagged = tagged.to_string();
    assert!(
        tagged.starts_with(crate::tls::UNTRUSTED_SMTP_CERT_MARKER),
        "{tagged}"
    );
    assert!(tagged.contains("CaUsedAsEndEntity"), "{tagged}");

    // Anything else is passed through untouched.
    let offline = anyhow::anyhow!("tcp connect: connection refused");
    assert_eq!(
        as_smtp_cert_error(offline).to_string(),
        "tcp connect: connection refused"
    );
}

#[test]
fn retries_transport_interruptions_but_not_tls_protocol_errors() {
    use std::io::{Error, ErrorKind};
    let classify = |kind| super::classify_connection_error(Error::from(kind).into());
    assert!(classify(ErrorKind::ConnectionReset).is::<super::RetryableConnection>());
    assert!(!classify(ErrorKind::InvalidData).is::<super::RetryableConnection>());
}

#[test]
fn parse_addrs_splits_and_trims() {
    assert_eq!(
        parse_addrs("a@x.com, Bob <b@y.com> ,, c@z.com"),
        vec!["a@x.com", "Bob <b@y.com>", "c@z.com"]
    );
    assert!(parse_addrs("").is_empty());
}

#[test]
fn parse_addrs_accepts_spreadsheet_and_outlook_lists() {
    for malformed in ["Bob <b@y.com", "\"Bob <b@y.com"] {
        assert_eq!(
            parse_addrs(&format!("{malformed}\tc@z.com\r\nd@w.com\r\n")),
            [malformed, "c@z.com", "d@w.com"]
        );
    }
    for separator in [",", "; ", "\t", "\r\n", " ", "  "] {
        assert_eq!(
            parse_addrs(&format!("a@x.com{separator}b@y.com")),
            ["a@x.com", "b@y.com"]
        );
    }
    assert_eq!(
        parse_addrs("a@x.com\tb@y.com\r\nc@z.com\td@z.com\r\n"),
        ["a@x.com", "b@y.com", "c@z.com", "d@z.com"]
    );
    assert_eq!(
        parse_addrs("Alice Smith <a@x.com>; \"Doe, Jane\" <b@y.com>"),
        ["Alice Smith <a@x.com>", "\"Doe, Jane\" <b@y.com>"]
    );
    assert_eq!(
        parse_addrs("Email\na@x.com\tinvalid"),
        ["Email", "a@x.com", "invalid"]
    );
    assert_eq!(
        parse_addrs(r#""A \" B" <a@x.com>; b@y.com"#),
        [r#""A \" B" <a@x.com>"#, "b@y.com"]
    );
}

#[test]
fn parse_addrs_keeps_quoted_and_bracketed_commas() {
    assert_eq!(
        parse_addrs("\"Doe, Jane\" <j@x.com>, a@y.com"),
        vec!["\"Doe, Jane\" <j@x.com>", "a@y.com"]
    );
    // Unterminated quote: the rest of the string stays one entry rather
    // than producing bogus half-recipients.
    assert_eq!(
        parse_addrs("\"Doe, Jane <j@x.com>"),
        vec!["\"Doe, Jane <j@x.com>"]
    );
}

#[test]
fn envelope_recipients_dedupes_case_insensitively() {
    let to = vec!["Alice <a@x.com>".to_string(), "b@y.com".to_string()];
    let cc = vec!["A@X.COM".to_string()];
    let bcc = vec!["b@y.com".to_string(), "c@z.com".to_string()];
    assert_eq!(
        super::envelope_recipients(&to, &cc, &bcc),
        vec!["a@x.com", "b@y.com", "c@z.com"]
    );
}

#[test]
fn build_message_rejects_undecodable_attachment() {
    let atts = vec![super::AttachmentInput {
        filename: "broken.bin".into(),
        mime: "application/octet-stream".into(),
        data: "not!!valid@@base64".into(),
        path: String::new(),
        inline_id: String::new(),
        alternative: false,
    }];
    let err = build_message(
        "Alice",
        "alice@x.com",
        "bob@y.com",
        "",
        "",
        false,
        "Subject",
        "body",
        "",
        &atts,
        "",
        "",
        "",
        "",
    )
    .expect_err("must fail instead of sending without the attachment");
    assert!(err.to_string().contains("broken.bin"), "{err:#}");
}

#[test]
fn build_message_reads_attachment_from_path() {
    let dir = std::env::temp_dir().join(format!("meron-att-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("notes.txt");
    std::fs::write(&path, b"from disk").unwrap();
    let build = |path: &std::path::Path| {
        let atts = vec![super::AttachmentInput {
            filename: "notes.txt".into(),
            mime: "text/plain".into(),
            path: path.to_string_lossy().into_owned(),
            ..Default::default()
        }];
        build_message(
            "Alice",
            "alice@x.com",
            "bob@y.com",
            "",
            "",
            false,
            "Subject",
            "body",
            "",
            &atts,
            "",
            "",
            "",
            "",
        )
    };
    let raw = build(&path).unwrap();
    let parsed = mailparse::parse_mail(&raw).unwrap();
    let part = parsed.subparts.iter().find(|part| {
        part.ctype.mimetype == "text/plain" && part.get_body_raw().unwrap() == b"from disk"
    });
    assert!(part.is_some(), "attachment read from the file");

    let err = build(&dir.join("missing.txt")).expect_err("a missing file must fail the build");
    assert!(err.to_string().contains("notes.txt"), "{err:#}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn build_message_addresses_quoted_comma_recipient() {
    let raw = build_message(
        "Alice",
        "alice@x.com",
        "\"Doe, Jane\" <j@x.com>",
        "",
        "",
        false,
        "Subject",
        "body",
        "",
        &[],
        "",
        "",
        "",
        "",
    )
    .expect("build_message");
    let raw = String::from_utf8(raw).expect("utf8");
    assert!(raw.contains("<j@x.com>"), "{raw}");
    // The display name must stay attached to the one recipient, not split
    // into a second bogus address.
    assert!(!raw.contains("<Doe>"), "{raw}");
}

#[test]
fn split_name_addr_handles_named_quoted_and_bare() {
    assert_eq!(
        split_name_addr("Alice Example <a@x.com>"),
        ("Alice Example".to_string(), "a@x.com".to_string())
    );
    assert_eq!(
        split_name_addr("\"Quoted Name\" <a@x.com>"),
        ("Quoted Name".to_string(), "a@x.com".to_string())
    );
    assert_eq!(
        split_name_addr(" a@x.com "),
        (String::new(), "a@x.com".to_string())
    );
    assert_eq!(
        split_name_addr("\"Doe, Jane\" <j@x.com>"),
        ("Doe, Jane".to_string(), "j@x.com".to_string())
    );
    assert_eq!(
        split_name_addr("\"Ada \\\"Lovelace\\\"\" <a@x.com>"),
        ("Ada \"Lovelace\"".to_string(), "a@x.com".to_string())
    );
}

#[test]
fn an_address_inside_a_quoted_name_is_never_the_recipient() {
    for (entry, name) in [
        (
            r#""Ada <eve@example.com>" <ada@example.com>"#,
            "Ada <eve@example.com>",
        ),
        (
            r#""Ada \" <eve@example.com>" <ada@example.com>"#,
            "Ada \" <eve@example.com>",
        ),
    ] {
        assert_eq!(bare_addr(entry), "ada@example.com");
        assert_eq!(crate::reply::bare_addr(entry), "ada@example.com");
        assert_eq!(
            split_name_addr(entry),
            (name.to_string(), "ada@example.com".to_string())
        );
    }
}

#[test]
fn bare_addr_strips_display_name() {
    assert_eq!(bare_addr("Alice <a@x.com>"), "a@x.com");
    assert_eq!(bare_addr("a@x.com"), "a@x.com");
}

#[test]
fn bare_id_strips_angle_brackets() {
    assert_eq!(bare_id("<id@host>"), "id@host");
    assert_eq!(bare_id(" id@host "), "id@host");
}

fn build(message_id: &str, bcc: &str, include_bcc: bool) -> String {
    let raw = build_message(
        "Alice",
        "alice@x.com",
        "bob@y.com",
        "",
        bcc,
        include_bcc,
        "Subject",
        "body",
        "",
        &[],
        "parent@x.com",
        "root@x.com parent@x.com",
        "",
        message_id,
    )
    .expect("build_message");
    String::from_utf8(raw).expect("utf8")
}

#[test]
fn build_message_emits_single_bracketed_message_id() {
    // Bare and pre-bracketed ids must both come out as a single <id@host>.
    for input in ["itest@x.com", "<itest@x.com>"] {
        let raw = build(input, "", false);
        assert!(raw.contains("Message-ID: <itest@x.com>"), "raw: {raw}");
        assert!(!raw.contains("<<"), "double-bracketed Message-ID in: {raw}");
    }
}

#[test]
fn build_message_threads_via_reply_headers() {
    let raw = build("", "", false);
    assert!(raw.contains("In-Reply-To: <parent@x.com>"), "raw: {raw}");
    assert!(
        raw.contains("References: <root@x.com> <parent@x.com>"),
        "raw: {raw}"
    );
}

#[test]
fn build_message_keeps_bcc_only_for_kept_copies() {
    let kept = build("", "secret@z.com", true);
    assert!(
        kept.contains("secret@z.com"),
        "kept copy must carry Bcc: {kept}"
    );
    let wire = build("", "secret@z.com", false);
    assert!(
        !wire.contains("secret@z.com"),
        "wire copy must not leak Bcc: {wire}"
    );
}

#[test]
fn inline_image_send_parses_back_with_media_refs() {
    // Full send-side/receive-side roundtrip for composer inline images:
    // the built MIME's `cid:` refs must come back from parse_message with
    // every `cid:` rewritten to the served `/media/<key>` path, so a
    // message sent from Meron renders its inline images in Meron too.
    use base64::Engine as _;
    use mailparse::MailHeaderMap as _;
    let mut atts = vec![
        super::AttachmentInput {
            filename: "pasted-image-1.png".into(),
            mime: "image/png".into(),
            data: base64::engine::general_purpose::STANDARD.encode([1u8, 2, 3]),
            path: String::new(),
            inline_id: "meron-image-1784002518563-a1b2c3d@meron".into(),
            alternative: false,
        },
        super::AttachmentInput {
            filename: "pasted-image-2.png".into(),
            mime: "image/png".into(),
            data: base64::engine::general_purpose::STANDARD.encode([9u8, 8, 7]),
            path: String::new(),
            inline_id: "meron-image-1784002609378-x9y8z7w@meron".into(),
            alternative: false,
        },
    ];
    let html = r#"<p>one</p><img src="cid:meron-image-1784002518563-a1b2c3d@meron" alt="pasted-image-1.png"><p>two</p><img src="cid:meron-image-1784002609378-x9y8z7w@meron" alt="pasted-image-2.png"><p>bye</p>"#;
    let raw = build_message(
        "Alice",
        "alice@x.com",
        "bob@y.com",
        "",
        "",
        false,
        "Subject",
        "plain fallback",
        html,
        &atts,
        "",
        "",
        "",
        "",
    )
    .expect("build_message");

    let mime = mailparse::parse_mail(&raw).unwrap();
    assert_eq!(mime.ctype.mimetype, "multipart/alternative");
    assert_eq!(mime.subparts.len(), 2);
    assert_eq!(mime.subparts[0].ctype.mimetype, "text/plain");
    let related = &mime.subparts[1];
    assert_eq!(related.ctype.mimetype, "multipart/related");
    assert_eq!(related.ctype.params["type"], "text/html");
    assert_eq!(related.subparts.len(), 3);
    assert_eq!(related.subparts[0].ctype.mimetype, "text/html");
    assert_eq!(related.subparts[0].get_body().unwrap().trim_end(), html);
    for (part, att) in related.subparts[1..].iter().zip(&atts) {
        assert_eq!(part.ctype.mimetype, "image/png");
        assert_eq!(
            part.headers.get_first_value("Content-Disposition").unwrap(),
            "inline"
        );
        assert_eq!(
            part.headers.get_first_value("Content-ID").unwrap(),
            format!("<{}>", att.inline_id)
        );
    }

    atts.push(super::AttachmentInput {
        filename: "notes.txt".into(),
        mime: "text/plain".into(),
        data: "bm90ZXM=".into(),
        path: String::new(),
        inline_id: String::new(),
        alternative: false,
    });
    let mixed_raw = build_message(
        "Alice",
        "alice@example.com",
        "bob@example.com",
        "",
        "",
        false,
        "Subject",
        "plain fallback",
        html,
        &atts,
        "",
        "",
        "",
        "",
    )
    .unwrap();
    let mixed = mailparse::parse_mail(&mixed_raw).unwrap();
    assert_eq!(mixed.ctype.mimetype, "multipart/mixed");
    assert_eq!(mixed.subparts.len(), 2);
    assert_eq!(mixed.subparts[0].ctype.mimetype, "multipart/alternative");
    assert_eq!(
        mixed.subparts[0].subparts[1].ctype.mimetype,
        "multipart/related"
    );
    let disposition = mixed.subparts[1].get_content_disposition();
    assert_eq!(
        disposition.disposition,
        mailparse::DispositionType::Attachment
    );
    assert_eq!(disposition.params["filename"], "notes.txt");

    let root = std::env::temp_dir().join(format!("meron-inline-roundtrip-{}", std::process::id()));
    let ctx = crate::parse::MediaCtx {
        root: root.clone(),
        account: "acct".into(),
        folder: "Sent".into(),
        uid: 1,
    };
    let msg = crate::parse::parse_message(&raw, Some(&ctx));
    let _ = std::fs::remove_dir_all(&root);

    let html_out = msg.body_html.expect("html kept");
    assert!(
        !html_out.contains("cid:"),
        "unrewritten cid ref: {html_out}"
    );
    assert!(html_out.contains("/media/acct/Sent/1/0.png"), "{html_out}");
    assert!(html_out.contains("/media/acct/Sent/1/1.png"), "{html_out}");
    assert_eq!(msg.attachments.len(), 2);
}

#[test]
fn an_invitation_is_another_form_of_its_message() {
    use base64::Engine as _;
    let ics = "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nEND:VCALENDAR\r\n";
    let calendar = super::AttachmentInput {
        filename: "invite.ics".into(),
        mime: "text/calendar; method=REQUEST; charset=utf-8".into(),
        data: base64::engine::general_purpose::STANDARD.encode(ics),
        alternative: true,
        ..Default::default()
    };
    let raw = build_message(
        "Sam",
        "sam@example.org",
        "maya@example.com",
        "",
        "",
        false,
        "Invitation: Review",
        "Sam invites you",
        "",
        &[calendar],
        "",
        "",
        "",
        "",
    )
    .unwrap();
    let mail = mailparse::parse_mail(&raw).unwrap();
    assert_eq!(mail.ctype.mimetype, "multipart/alternative");
    assert_eq!(mail.subparts.len(), 2);
    let part = &mail.subparts[1];
    assert_eq!(part.ctype.mimetype, "text/calendar");
    assert_eq!(part.ctype.params["method"], "REQUEST");
    assert_eq!(part.get_body().unwrap(), ics);
}
