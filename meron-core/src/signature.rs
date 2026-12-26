//! The signatures a message from an account can carry, and one in a message
//! written outside the composer. The composer's own rules are in the
//! frontend's `lib/signature.ts`; what is inserted here must be what it would
//! insert, for it to know the signature again when the draft is opened.

use anyhow::{Context, Result, ensure};
use regex::Regex;
use rusqlite::Connection;
use std::sync::LazyLock;

use crate::store::{self, AccountSignature, SignatureMode};

/// The id the app-wide signature is offered under. An account's own are under
/// `own:` and theirs, which can be anything, `app` included.
const APP: &str = "app";

/// The id of a signature saved before accounts had several.
const LEGACY_ID: &str = "default";

#[derive(Debug, PartialEq)]
pub struct Offered {
    pub id: String,
    /// Blank for an unnamed one, and the app's.
    pub name: String,
    pub html: String,
    /// Whether a new message starts with it.
    pub default: bool,
}

/// The signatures `account` offers: each of its own with something in it, and
/// the app-wide one while the account follows it.
pub fn offered(conn: &Connection, account: &str) -> Result<Vec<Offered>> {
    // Without this an unknown account would read as one that follows the
    // app-wide signature.
    ensure!(
        store::account_engine(conn, account)?.is_some_and(|engine| engine != "rss")
            && account != store::LOCAL_ACCOUNT_ID,
        "unknown mail account: {account}"
    );
    let own = store::account_signature(conn, account)?;
    let settings = store::settings_get(conn, &["signature".to_string()])?;
    let app = settings["signature"].as_str().unwrap_or_default();
    Ok(offered_of(own.as_ref(), app))
}

fn offered_of(own: Option<&AccountSignature>, app: &str) -> Vec<Offered> {
    let mode = own.map(|own| own.mode).unwrap_or_default();
    let mut out = Vec::new();
    if let Some(own) = own {
        let mut add = |id: &str, name: &str, html: &str, default: bool| {
            out.push(Offered {
                id: format!("own:{id}"),
                name: name.to_string(),
                html: html.to_string(),
                default: default && mode == SignatureMode::Custom,
            })
        };
        if own.signatures.is_empty() {
            add(LEGACY_ID, "", &own.html, true);
        }
        for signature in &own.signatures {
            let default = own.default_id.as_deref() == Some(signature.id.as_str());
            add(&signature.id, &signature.name, &signature.html, default);
        }
    }
    if mode == SignatureMode::Global {
        out.push(Offered {
            id: APP.to_string(),
            name: String::new(),
            html: app.to_string(),
            default: true,
        });
    }
    out.retain(|signature| !is_blank(&signature.html));
    out
}

/// The signature `chosen` names: an id of [`offered`], or `default` for the
/// one a new message starts with, none if the account starts without.
pub fn chosen(conn: &Connection, account: &str, chosen: &str) -> Result<Option<Offered>> {
    let mut all = offered(conn, account)?.into_iter();
    if chosen == "default" {
        return Ok(all.find(|signature| signature.default));
    }
    all.find(|signature| signature.id == chosen)
        .map(Some)
        .context("signature must be default or an id from list_signatures")
}

fn is_blank(html: &str) -> bool {
    static CONTENT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)<(img|hr|br)\b[^>]*>").unwrap());
    let shown = CONTENT.replace_all(html, "x");
    without_tags(&shown)
        .to_lowercase()
        .replace("&nbsp;", " ")
        .trim()
        .is_empty()
}

fn without_tags(html: &str) -> std::borrow::Cow<'_, str> {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").unwrap());
    TAG.replace_all(html, "")
}

/// A signature's plain text form, as the frontend's `signatureToText`.
pub fn to_text(html: &str) -> String {
    static BREAK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)</(p|div|li|tr|h[1-6]|blockquote|pre)>|<(br|hr)\s*/?>").unwrap()
    });
    static ENTITY: LazyLock<[(Regex, &str); 6]> = LazyLock::new(|| {
        [
            ("&nbsp;", " "),
            ("&lt;", "<"),
            ("&gt;", ">"),
            ("&quot;", "\""),
            ("&#39;", "'"),
            ("&amp;", "&"),
        ]
        .map(|(entity, text)| (Regex::new(&format!("(?i){entity}")).unwrap(), text))
    });
    let broken = BREAK.replace_all(html, "\n");
    let mut text = without_tags(&broken).into_owned();
    for (entity, plain) in ENTITY.iter() {
        text = entity.replace_all(&text, *plain).into_owned();
    }
    let lines: Vec<&str> = text.split('\n').map(str::trim).collect();
    lines.join("\n").trim().to_string()
}

/// An image embedded in a signature, as a message carries it.
#[derive(Debug, PartialEq)]
pub struct InlineImage {
    pub inline_id: String,
    pub mime: String,
    /// Base64.
    pub data: String,
}

/// `html` with its embedded images taken out, each shown by its id: mail
/// programs don't show `data:` images. `new_id` makes the ids.
pub fn with_inline_images(
    html: &str,
    mut new_id: impl FnMut() -> String,
) -> (String, Vec<InlineImage>) {
    static EMBEDDED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)(<img\b[^>]*?\ssrc=)["']data:(image/[a-z0-9.+-]+);base64,([^"']+)["']"#)
            .unwrap()
    });
    let mut images: Vec<InlineImage> = Vec::new();
    let html = EMBEDDED.replace_all(html, |found: &regex::Captures| {
        let known = images.iter().position(|image| image.data == found[3]);
        let at = known.unwrap_or_else(|| {
            images.push(InlineImage {
                inline_id: new_id(),
                mime: found[2].to_lowercase(),
                data: found[3].to_string(),
            });
            images.len() - 1
        });
        format!("{}\"cid:{}\"", &found[1], images[at].inline_id)
    });
    (html.into_owned(), images)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ids(own: serde_json::Value, app: &str) -> Vec<(String, bool)> {
        let own: Option<AccountSignature> = serde_json::from_value(own).unwrap();
        offered_of(own.as_ref(), app)
            .into_iter()
            .map(|signature| (signature.id, signature.default))
            .collect()
    }

    fn id(id: &str, default: bool) -> (String, bool) {
        (id.to_string(), default)
    }

    #[test]
    fn an_account_offers_its_own_and_the_app_wide_while_it_follows_it() {
        let two = json!([
            {"id": "app", "name": "Work", "html": "<p>Ada</p>"},
            {"id": "b", "name": "Blank", "html": "<p>&NBSP;</p>"},
            {"id": "c", "name": "", "html": "<img src=\"https://example.com/a.png\">"},
        ]);
        assert_eq!(ids(json!(null), "<p>App</p>"), [id("app", true)]);
        assert_eq!(ids(json!(null), "<p></p>"), []);
        assert_eq!(
            ids(json!({"mode": "global", "signatures": two}), "App"),
            [id("own:app", false), id("own:c", false), id("app", true)]
        );
        assert_eq!(
            ids(
                json!({"mode": "custom", "signatures": two, "defaultId": "c"}),
                "App"
            ),
            [id("own:app", false), id("own:c", true)]
        );
        assert_eq!(
            ids(json!({"mode": "none", "html": "<p>Old</p>"}), "App"),
            [id("own:default", false)]
        );
        assert_eq!(
            ids(json!({"mode": "custom", "html": "<p>Old</p>"}), "App"),
            [id("own:default", true)]
        );
    }

    #[test]
    fn a_signature_is_chosen_from_what_is_stored() {
        let conn = Connection::open_in_memory().unwrap();
        store::run_migrations(&conn).unwrap();
        conn.execute(
            "INSERT INTO accounts(id, engine, provider, prefs) VALUES('mail', 'mail', 'custom', '{}'), ('feeds', 'rss', '', '{}')",
            [],
        )
        .unwrap();
        assert_eq!(chosen(&conn, "mail", "default").unwrap(), None);
        store::setting_set(&conn, "signature", &json!("<p>App</p>")).unwrap();
        let html = |id: &str| chosen(&conn, "mail", id).map(|found| found.unwrap().html);
        assert_eq!(html("default").unwrap(), "<p>App</p>");
        store::set_account_signature(
            &conn,
            "mail",
            Some(&json!({"mode": "custom", "defaultId": "b", "signatures": [
                {"id": "a", "name": "Home", "html": "<p>A</p>"},
                {"id": "b", "name": "Work", "html": "<p>B</p>"},
            ]})),
        )
        .unwrap();
        assert_eq!(html("default").unwrap(), "<p>B</p>");
        assert_eq!(html("own:a").unwrap(), "<p>A</p>");
        for account in ["nobody", "feeds", store::LOCAL_ACCOUNT_ID] {
            assert!(offered(&conn, account).is_err(), "{account}");
        }
        // Not offered while the account doesn't follow it.
        assert!(html("app").is_err());
        assert!(html("a").is_err());
    }

    #[test]
    fn a_signature_reads_as_the_composer_writes_it_in_plain_text() {
        for (html, text) in [
            (
                "<p>Ada &amp; Co</p><p></p><p>  Room 4<br>Floor <strong>2</strong></p>",
                "Ada & Co\n\nRoom 4\nFloor 2",
            ),
            ("<p>&lt;ada@example.com&gt;&nbsp;</p>", "<ada@example.com>"),
            ("<img src=\"https://example.com/a.png\">", ""),
        ] {
            assert_eq!(to_text(html), text, "{html}");
        }
    }

    #[test]
    fn embedded_images_go_by_id_once_each() {
        let mut next = 0;
        let (html, images) = with_inline_images(
            r#"<p><img src="data:image/PNG;base64,AAAA" alt="a"><img alt="b" src="data:image/png;base64,AAAA"><img src="https://example.com/a.png"></p>"#,
            || {
                next += 1;
                format!("i{next}")
            },
        );
        assert_eq!(
            html,
            r#"<p><img src="cid:i1" alt="a"><img alt="b" src="cid:i1"><img src="https://example.com/a.png"></p>"#
        );
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].mime, "image/png");
    }
}
