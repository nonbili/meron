//! "Show original": one message's raw source, cut to a size worth reading,
//! with a summary of the headers people look a message up for and how the
//! receiving server judged where it came from (Authentication-Results).
//!
//! The desktop builds the same summary in Go (desktop/source_window.go); the
//! two answer with the same shape.

use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use serde_json::{Value, json};

/// The most of a message's source shown. The rest, attachments mostly, is
/// only in the saved .eml: megabytes of base64 help no one reading.
pub const SOURCE_VIEW_LIMIT: usize = 2 << 20;

/// The headers the summary lists, in this order, when present.
const SUMMARY_HEADERS: [&str; 7] = [
    "From",
    "Reply-To",
    "To",
    "Cc",
    "Date",
    "Subject",
    "Message-ID",
];

/// One verdict from an Authentication-Results header: the method (spf, dkim,
/// dmarc), its result, and the domain it vouches for when given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AuthResult {
    pub method: String,
    pub result: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub domain: String,
}

/// `{size, source, truncated, shown, lossy, headers, auth, authServer}` for a
/// raw message, showing at most `limit` bytes of it.
pub fn summarize(raw: &[u8], limit: usize) -> Value {
    let mut shown = &raw[..raw.len().min(limit)];
    let truncated = raw.len() > shown.len();
    if truncated {
        shown = without_cut_character(shown);
    }
    let (server, auth) = auth_results(shown);
    // A NUL is valid UTF-8 but ends the text for some clipboards, so it is
    // shown as the visible ␀ and the text counts as inexact.
    let has_nul = shown.contains(&0);
    let mut text = String::from_utf8_lossy(shown).into_owned();
    if has_nul {
        text = text.replace('\0', "\u{2400}");
    }
    json!({
        "size": raw.len(),
        "source": text,
        "truncated": truncated,
        "shown": shown.len(),
        // Bytes that aren't UTF-8 (8-bit legacy charsets) arrive as U+FFFD, so
        // the text shown and copied isn't the message byte for byte.
        "lossy": has_nul || std::str::from_utf8(shown).is_err(),
        "headers": header_summary(shown),
        "auth": auth,
        "authServer": server,
    })
}

/// The header block, which may end in the shown part only: a message's
/// headers come before its body. Parsed with the end of headers appended, so
/// a cut-short block still parses.
fn headers(raw: &[u8]) -> Vec<mailparse::MailHeader<'_>> {
    let crlf = find(raw, b"\r\n\r\n");
    let lf = find(raw, b"\n\n");
    let end = match (crlf, lf) {
        (Some(a), Some(b)) => a.min(b),
        (a, b) => a.or(b).unwrap_or(raw.len()),
    };
    let block = &raw[..end];
    match mailparse::parse_headers(block) {
        Ok((headers, _)) => headers,
        Err(_) => Vec::new(),
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn first_header(headers: &[mailparse::MailHeader<'_>], name: &str) -> Option<String> {
    headers
        .iter()
        .find(|header| header.get_key_ref().eq_ignore_ascii_case(name))
        .map(|header| header.get_value())
}

/// The summary's headers, decoded for reading. Missing ones are left out.
fn header_summary(raw: &[u8]) -> Vec<Value> {
    let headers = headers(raw);
    SUMMARY_HEADERS
        .iter()
        .filter_map(|name| {
            let value = first_header(&headers, name)?;
            let value = value.trim();
            (!value.is_empty()).then(|| json!({ "name": name, "value": value }))
        })
        .collect()
}

/// The SPF, DKIM and DMARC verdicts of the topmost Authentication-Results
/// header, and the server that wrote it (its authserv-id). That is normally
/// the receiving server, but nothing proves it: a server that adds none
/// passes on whatever the sender wrote, which is why the view names the
/// server beside the verdicts. Every verdict is kept: a message signed twice
/// has a DKIM result for each signature.
pub fn auth_results(raw: &[u8]) -> (String, Vec<AuthResult>) {
    let headers = headers(raw);
    let Some(value) = first_header(&headers, "Authentication-Results") else {
        return (String::new(), Vec::new());
    };
    let cleaned = without_header_comments(&value);
    let mut clauses = cleaned.split(';');
    // Without its server the header is malformed, and the view would have no
    // one to name beside the verdicts: they stay in the raw source only.
    let Some(server) = clauses
        .next()
        .and_then(|clause| clause.split_whitespace().next())
    else {
        return (String::new(), Vec::new());
    };
    let mut results = Vec::new();
    for clause in clauses {
        let Some(found) = AUTH_RESULT_CLAUSE.captures(clause) else {
            continue;
        };
        let method = found[1].to_ascii_lowercase();
        if !matches!(method.as_str(), "spf" | "dkim" | "dmarc") {
            continue;
        }
        let rest = &clause[found.get(0).map_or(0, |all| all.end())..];
        let domain = auth_result_domain(&method, rest);
        results.push(AuthResult {
            method,
            result: found[2].to_ascii_lowercase(),
            domain,
        });
    }
    (server.to_string(), results)
}

/// A result clause starts "method = result", with optional space around "="
/// and an optional method version, as in "dkim/1=pass" (RFC 8601).
static AUTH_RESULT_CLAUSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*([A-Za-z0-9-]+)(?:\s*/\s*[0-9]+)?\s*=\s*([A-Za-z0-9-]+)").unwrap()
});

/// A property, "ptype.name = value", where the value may be quoted.
static AUTH_RESULT_PROPERTY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:^|\s)([a-z0-9-]+\.[a-z0-9-]+)\s*=\s*("(?:[^"\\]|\\.)*"|[^\s;"]+)"#)
        .unwrap()
});

/// The properties naming the domain each verdict is about, best first: the
/// DKIM signing domain (header.d, the identity header.i only without it), the
/// SPF envelope sender or else the HELO name, the DMARC From domain.
fn domain_properties(method: &str) -> &'static [&'static str] {
    match method {
        "dkim" => &["header.d", "header.i"],
        "spf" => &["smtp.mailfrom", "smtp.helo"],
        "dmarc" => &["header.from"],
        _ => &[],
    }
}

/// The domain a verdict is about, from its properties. A property's value may
/// be quoted; text inside another quoted value, such as a reason="...", is
/// never taken for a property.
fn auth_result_domain(method: &str, properties: &str) -> String {
    let in_quotes = quoted_spans(properties);
    let mut found: Vec<(String, String)> = Vec::new();
    for captures in AUTH_RESULT_PROPERTY.captures_iter(properties) {
        let (Some(name), Some(value)) = (captures.get(1), captures.get(2)) else {
            continue;
        };
        if in_quotes[name.start()] {
            continue;
        }
        let name = name.as_str().to_ascii_lowercase();
        if !found.iter().any(|(known, _)| *known == name) {
            found.push((name, value.as_str().trim_matches('"').to_string()));
        }
    }
    for wanted in domain_properties(method) {
        if let Some((_, value)) = found
            .iter()
            .find(|(name, value)| name == wanted && !value.is_empty())
        {
            return match value.rfind('@') {
                Some(at) => value[at + 1..].to_string(),
                None => value.clone(),
            };
        }
    }
    String::new()
}

/// Marks each byte of `value` that lies inside a "quoted string".
fn quoted_spans(value: &str) -> Vec<bool> {
    let bytes = value.as_bytes();
    let mut inside = vec![false; bytes.len() + 1];
    let (mut quoted, mut escaped) = (false, false);
    for (i, &c) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
        } else if quoted && c == b'\\' {
            escaped = true;
        } else if c == b'"' {
            quoted = !quoted;
            inside[i] = true;
            continue;
        }
        inside[i] = quoted;
    }
    inside
}

/// Blanks out a header's (comments), which may nest and hold a ";", and the
/// ";" inside "quoted strings", so splitting on ";" finds only the real
/// clause boundaries.
fn without_header_comments(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let (mut depth, mut quoted, mut escaped) = (0usize, false, false);
    for mut c in value.chars() {
        if escaped {
            escaped = false;
            if depth == 0 {
                out.push(' ');
            }
            continue;
        }
        if c == '\\' && (quoted || depth > 0) {
            escaped = true;
            continue;
        }
        if quoted {
            if c == '"' {
                quoted = false;
            }
            if c == ';' {
                c = ' ';
            }
        } else if c == '(' {
            depth += 1;
            continue;
        } else if c == ')' && depth > 0 {
            depth -= 1;
            if depth == 0 {
                out.push(' ');
            }
            continue;
        } else if depth > 0 {
            continue;
        } else if c == '"' {
            quoted = true;
        }
        out.push(c);
    }
    out
}

/// Drops the start of a character the display limit cut through, which would
/// otherwise show as U+FFFD though nothing is wrong with the message. Bytes
/// that are invalid for any other reason stay, and are flagged as lossy.
fn without_cut_character(shown: &[u8]) -> &[u8] {
    // The last character starts at most three bytes back, at the first byte
    // that isn't a continuation byte.
    let Some(start) = (shown.len().saturating_sub(3)..shown.len())
        .rev()
        .find(|&at| shown[at] & 0xC0 != 0x80)
    else {
        return shown;
    };
    // Only a valid start of a character that the end cut short: input that
    // ends early is the one error without a length.
    match std::str::from_utf8(&shown[start..]) {
        Err(error) if error.valid_up_to() == 0 && error.error_len().is_none() => &shown[..start],
        _ => shown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MESSAGE: &[u8] = concat!(
        "Authentication-Results: mx.example.net (Postfix; checked);\r\n",
        " spf=pass (sender ok) smtp.mailfrom=alice@example.org;\r\n",
        " dkim=pass header.d=example.org header.s=one reason=\"header.d=fake.test; ok\";\r\n",
        " dkim/1 = fail header.i=@other.example.org;\r\n",
        " dmarc=pass header.from=example.org;\r\n",
        " arc=none\r\n",
        "Authentication-Results: forged.example.com; spf=fail\r\n",
        "From: =?UTF-8?Q?Alice_=C3=A9?= <alice@example.org>\r\n",
        "To: Bob <bob@example.com>\r\n",
        "Subject: Hello\r\n",
        " there\r\n",
        "Message-ID: <one@example.org>\r\n",
        "\r\n",
        "Body\r\n",
    )
    .as_bytes();

    #[test]
    fn summarizes_headers_and_auth_results() {
        let summary = summarize(MESSAGE, SOURCE_VIEW_LIMIT);
        assert_eq!(summary["size"], MESSAGE.len());
        assert_eq!(summary["truncated"], false);
        assert_eq!(summary["lossy"], false);
        assert_eq!(summary["authServer"], "mx.example.net");
        assert_eq!(
            summary["headers"],
            json!([
                { "name": "From", "value": "Alice é <alice@example.org>" },
                { "name": "To", "value": "Bob <bob@example.com>" },
                { "name": "Subject", "value": "Hello there" },
                { "name": "Message-ID", "value": "<one@example.org>" },
            ])
        );
        assert_eq!(
            summary["auth"],
            json!([
                { "method": "spf", "result": "pass", "domain": "example.org" },
                { "method": "dkim", "result": "pass", "domain": "example.org" },
                { "method": "dkim", "result": "fail", "domain": "other.example.org" },
                { "method": "dmarc", "result": "pass", "domain": "example.org" },
            ])
        );
    }

    #[test]
    fn cuts_at_a_character_boundary_and_flags_lossy_bytes() {
        let raw = "Subject: é\r\n\r\nééé".as_bytes();
        // One byte into the last "é".
        let summary = summarize(raw, raw.len() - 1);
        assert_eq!(summary["truncated"], true);
        assert_eq!(summary["lossy"], false);
        assert_eq!(summary["shown"], raw.len() - 2);
        assert!(summary["source"].as_str().unwrap().ends_with("éé"));

        // An invalid byte at the cut stays, and marks the text inexact.
        let raw = b"Subject: x\r\n\r\nab\xc0z";
        let summary = summarize(raw, raw.len() - 1);
        assert_eq!(summary["shown"], raw.len() - 1);
        assert_eq!(summary["lossy"], true);
        let raw = b"Subject: x\r\n\r\nab\xe0\x80z";
        assert_eq!(summarize(raw, raw.len() - 1)["lossy"], true);

        let summary = summarize(b"Subject: x\r\n\r\n\xff\0", SOURCE_VIEW_LIMIT);
        assert_eq!(summary["lossy"], true);
        assert!(
            summary["source"]
                .as_str()
                .unwrap()
                .ends_with("\u{FFFD}\u{2400}")
        );
    }

    #[test]
    fn malformed_auth_results_give_no_verdicts() {
        let (server, results) = auth_results(b"Authentication-Results: ; spf=pass\r\n\r\n");
        assert_eq!(server, "");
        assert!(results.is_empty());
        assert_eq!(summarize(b"no headers here", 100)["auth"], json!([]));
    }
}
