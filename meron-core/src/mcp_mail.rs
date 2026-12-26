//! Constrained mail mutations used by the desktop MCP adapter. Approval lives
//! in the desktop host; this layer preserves the exact approved IMAP UID set.
use crate::{engine::Engine, imap, mail_model, signature, store};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

const MAX_MESSAGES: usize = 1000;

/// What a draft written over MCP may be made of: what the composer keeps when
/// the user opens it. No images: opening the draft would load them, telling
/// whoever a client was talked into naming that it was opened, and whatever
/// the address carries.
const DRAFT_TAGS: [&str; 26] = [
    "a",
    "b",
    "blockquote",
    "br",
    "code",
    "del",
    "div",
    "em",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "i",
    "li",
    "ol",
    "p",
    "pre",
    "s",
    "span",
    "strike",
    "strong",
    "u",
    "ul",
];

const MAX_DRAFT_HTML: usize = 128 * 1024;

/// A client's HTML for a draft, as it is saved, and its plain text version.
/// An element the composer would lose is refused by name rather than
/// flattened; attributes other than links' addresses are dropped.
fn draft_html(source: &str) -> Result<(String, String)> {
    ensure!(source.len() <= MAX_DRAFT_HTML, "html exceeds 128 KiB");
    let parsed = scraper::Html::parse_fragment(source);
    let unsupported: std::collections::BTreeSet<&str> = parsed
        .root_element()
        .descendants()
        .filter_map(|node| node.value().as_element())
        .map(|element| element.name())
        .filter(|name| *name != "html" && !DRAFT_TAGS.contains(name))
        .collect();
    ensure!(
        unsupported.is_empty(),
        "Drafts can't contain these HTML elements: {}. Use only: {}",
        unsupported.into_iter().collect::<Vec<_>>().join(", "),
        DRAFT_TAGS.join(", ")
    );
    let html = ammonia::Builder::empty()
        .tags(DRAFT_TAGS.into_iter().collect())
        .add_tag_attributes("a", ["href"])
        .add_tag_attributes("ol", ["start"])
        // Marks a reply's quote, which is folded.
        .add_tag_attribute_values("blockquote", "type", ["cite"])
        .url_schemes(["http", "https", "mailto", "tel"].into_iter().collect())
        .url_relative(ammonia::UrlRelative::Deny)
        .link_rel(None)
        .clean(source)
        .to_string();
    let text = crate::parse::html_to_text(&html);
    ensure!(!text.trim().is_empty(), "html has no text");
    Ok((html, text))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Compose {
    account: String,
    /// Plain text; unless `html`, which then is what the message says.
    #[serde(default)]
    body: String,
    #[serde(default)]
    html: String,
    /// The signature to end with: see [`signature::chosen`]. Empty for none.
    #[serde(default)]
    signature: String,
}

/// What a client wrote as the message to save or send: `{ html, text,
/// attachments }`, `html` empty for a plain text one. The signature is put
/// where the composer puts it, so that opening the draft finds it there.
pub fn compose(engine: &Engine, value: &Value) -> Result<Value> {
    let input: Compose = serde_json::from_value(value.clone())?;
    let signature = match input.signature.as_str() {
        "" => None,
        chosen => signature::chosen(&engine.db.lock().unwrap(), &input.account, chosen)?,
    };
    composed(
        &input.body,
        &input.html,
        signature.as_ref().map(|s| &*s.html),
    )
}

fn composed(body: &str, html: &str, signature: Option<&str>) -> Result<Value> {
    let (mut html, mut text) = match html {
        "" => (String::new(), body.to_string()),
        html => draft_html(html)?,
    };
    let mut attachments = Vec::new();
    if let Some(signature) = signature {
        let signed = signature::to_text(signature);
        if !html.is_empty() {
            let (shown, images) = signature::with_inline_images(signature, || {
                format!("meron-image-{}@meron", uuid::Uuid::new_v4().simple())
            });
            html = format!("{html}<p></p>{shown}");
            attachments.extend(images.into_iter().map(|image| {
                let extension = image.mime.trim_start_matches("image/").replace("svg+xml", "svg");
                json!({
                    "filename": format!("{}.{extension}", image.inline_id.trim_end_matches("@meron")),
                    "mime": image.mime,
                    "inline_id": image.inline_id,
                    "data": image.data,
                })
            }));
        } else {
            ensure!(
                !signed.is_empty(),
                "This signature is only an image, which a plain text message can't show"
            );
        }
        if !signed.is_empty() {
            text = format!("{}\n\n{signed}", text.trim_end_matches('\n'));
        }
    }
    Ok(json!({"html": html, "text": text, "attachments": attachments}))
}

/// The start of a signature, enough for a client to tell which it is.
const SIGNATURE_PREVIEW: usize = 200;

/// The signatures `account` offers: `{ signatures: [{ id, name, default,
/// text }] }`.
pub fn signatures(engine: &Engine, value: &Value) -> Result<Value> {
    let account = value
        .get("account")
        .and_then(Value::as_str)
        .context("account is required")?;
    let offered = signature::offered(&engine.db.lock().unwrap(), account)?;
    let signatures: Vec<Value> = offered
        .iter()
        .map(|offered| {
            let text: String = signature::to_text(&offered.html)
                .chars()
                .take(SIGNATURE_PREVIEW)
                .collect();
            json!({"id": offered.id, "name": offered.name, "default": offered.default, "text": text})
        })
        .collect();
    Ok(json!({ "signatures": signatures }))
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub account: String,
    pub folder: String,
    #[serde(default)]
    pub uids: Vec<u32>,
    #[serde(default)]
    pub empty_trash: bool,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct DeleteSnapshot {
    pub account: String,
    pub folder: String,
    pub uidvalidity: u32,
    pub uids: Vec<u32>,
    pub messages: Vec<Value>,
}

fn validate_uids(uids: &[u32]) -> Result<()> {
    ensure!(
        !uids.is_empty() && uids.len() <= MAX_MESSAGES,
        "Select 1–1000 messages"
    );
    let unique: std::collections::HashSet<_> = uids.iter().collect();
    ensure!(
        !uids.contains(&0) && unique.len() == uids.len(),
        "Invalid or duplicate message UID"
    );
    Ok(())
}

pub async fn prepare_delete(engine: &Arc<Engine>, value: Value) -> Result<Value> {
    let selection: Selection = serde_json::from_value(value)?;
    ensure!(
        !selection.account.is_empty() && !selection.folder.is_empty(),
        "Account and folder are required"
    );
    if !selection.empty_trash {
        validate_uids(&selection.uids)?;
    }
    let account = selection.account.clone();
    let snapshot = engine.with_read_session(&account, |session| {
        let selection = selection.clone();
        Box::pin(async move {
            let Selection { account, folder, mut uids, empty_trash } = selection;
            if empty_trash {
                ensure!(imap::find_trash_folder(session).await?.as_deref() == Some(folder.as_str()), "Only Trash can be emptied");
                uids = imap::list_all_uids(session, &folder).await?.into_iter().collect();
                uids.sort_unstable();
                if !uids.is_empty() { validate_uids(&uids)?; }
            }
            ensure!(session.capabilities().await?.has_str("UIDPLUS"), "Permanent deletion through MCP requires IMAP UIDPLUS");
            let validity = session.select(&folder).await?.uid_validity.context("Missing UIDVALIDITY")?;
            ensure!(validity != 0, "Invalid UIDVALIDITY");
            let headers = imap::fetch_headers_by_uid(session, &folder, &uids).await?;
            let after = session.select(&folder).await?.uid_validity;
            ensure!(after == Some(validity), "Mailbox changed; request a new preview");
            ensure!(headers.len() == uids.len(), "Some messages no longer exist; request a new preview");
            let messages = headers.into_iter().map(|m| json!({"uid":m.uid,"subject":m.subject,"from":m.from_addr,"date":m.date})).collect();
            Ok(DeleteSnapshot {account,folder,uidvalidity:validity,uids,messages})
        })
    }).await?;
    Ok(serde_json::to_value(snapshot)?)
}

pub async fn delete(engine: &Arc<Engine>, value: Value) -> Result<Value> {
    let snapshot: DeleteSnapshot = serde_json::from_value(value)?;
    if snapshot.uids.is_empty() {
        return Ok(json!({"ok":true,"deleted":0}));
    }
    validate_uids(&snapshot.uids)?;
    ensure!(snapshot.uidvalidity != 0, "Missing UIDVALIDITY");
    let account = snapshot.account.clone();
    engine
        .with_write_session(&account, |session| {
            let snapshot = snapshot.clone();
            Box::pin(async move {
                imap::expunge_uids_checked(
                    session,
                    &snapshot.folder,
                    &snapshot.uids,
                    snapshot.uidvalidity,
                )
                .await
            })
        })
        .await?;
    let db = engine.db.lock().unwrap();
    store::delete_messages_by_uid(&db, &account, &snapshot.folder, &snapshot.uids)?;
    mail_model::mutation_result(
        json!({"ok":true,"deleted":snapshot.uids.len(),"permanent":true}),
        &db,
        &account,
        "",
        &snapshot.folder,
        None,
        None,
        None,
        true,
    )
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Organize {
    account: String,
    folder: String,
    uids: Vec<u32>,
    action: String,
    #[serde(default)]
    target_folder: String,
}

pub async fn organize(engine: &Arc<Engine>, value: Value) -> Result<Value> {
    let input: Organize = serde_json::from_value(value)?;
    validate_uids(&input.uids)?;
    ensure!(
        !input.account.is_empty() && !input.folder.is_empty(),
        "Account and folder are required"
    );
    ensure!(
        matches!(
            input.action.as_str(),
            "mark_read" | "mark_unread" | "star" | "unstar" | "archive" | "trash" | "move"
        ),
        "Unknown organization action"
    );
    let account = input.account.clone();
    // Read before a move, to tell its copies from other mail in the target.
    let moved_ids = if matches!(input.action.as_str(), "archive" | "trash" | "move") {
        let cached = store::cached_message_ids(
            &engine.db.lock().unwrap(),
            &account,
            &input.folder,
            &input.uids,
        )?;
        crate::engine::moved_message_ids(engine, &account, &input.folder, &input.uids, cached).await
    } else {
        None
    };
    let target = match input.action.as_str() {
        "mark_read" | "mark_unread" | "star" | "unstar" => {
            let _noted = engine
                .local_flag_writes
                .writing(&account, &input.folder, &input.uids);
            engine
                .with_flag_write_session(
                    &account,
                    |session| {
                        let folder = input.folder.clone();
                        Box::pin(async move { imap::prepare_flag_update(session, &folder).await })
                    },
                    |session| {
                        let input = input.clone();
                        Box::pin(async move {
                            match input.action.as_str() {
                                "mark_read" | "mark_unread" => {
                                    imap::store_seen(
                                        session,
                                        &input.uids,
                                        input.action == "mark_read",
                                    )
                                    .await
                                }
                                _ => {
                                    imap::store_starred(
                                        session,
                                        &input.uids,
                                        input.action == "star",
                                    )
                                    .await
                                }
                            }
                        })
                    },
                )
                .await?;
            None
        }
        _ => {
            // Resolved the way the apps resolve it, so all archive to one folder.
            let archive = if input.action == "archive" {
                crate::engine::archive_folder(engine, &account)
                    .await?
                    .context("Archive folder not found")?
            } else {
                String::new()
            };
            engine
                .with_write_session(&account, |session| {
                    let input = input.clone();
                    let archive = archive.clone();
                    Box::pin(async move {
                        let target = match input.action.as_str() {
                            "archive" => archive,
                            "trash" => imap::find_trash_folder(session)
                                .await?
                                .context("Trash folder not found")?,
                            "move" if !input.target_folder.is_empty() => input.target_folder,
                            _ => bail!("Target folder is required"),
                        };
                        ensure!(
                            target != input.folder,
                            "Messages are already in the target folder"
                        );
                        imap::move_to_folder_checked(session, &input.folder, &target, &input.uids)
                            .await?;
                        Ok(Some(target))
                    })
                })
                .await?
        }
    };
    if target.is_none() {
        let db = engine.db.lock().unwrap();
        let seen = match input.action.as_str() {
            "mark_read" => Some(true),
            "mark_unread" => Some(false),
            _ => None,
        };
        let starred = match input.action.as_str() {
            "star" => Some(true),
            "unstar" => Some(false),
            _ => None,
        };
        for uid in &input.uids {
            if let Some(seen) = seen {
                store::update_message_seen(&db, &account, &input.folder, *uid, seen)?;
            }
            if let Some(starred) = starred {
                store::update_message_starred(&db, &account, &input.folder, *uid, starred)?;
            }
        }
        let result = mail_model::mutation_result(
            json!({"ok":true,"changed":input.uids.len()}),
            &db,
            &account,
            "",
            &input.folder,
            None,
            seen,
            starred,
            true,
        );
        drop(db);
        // Reading starts the clock of rules that act a while after it.
        if seen == Some(true) {
            crate::engine::schedule_due_rules(engine, &account, &input.folder);
        }
        return result;
    }
    // Refresh the move destination on a read session. The write is never retried.
    let refresh_folder = target.as_deref().unwrap_or(&input.folder);
    let refresh = crate::engine::refresh_written_folder(
        engine,
        &account,
        refresh_folder,
        50.max(input.uids.len() as u32),
    )
    .await;
    let db = engine.db.lock().unwrap();
    if let Some(ref target) = target {
        store::delete_messages_by_uid(&db, &account, &input.folder, &input.uids)?;
        store::ensure_folder(&db, &account, target)?;
    }
    let warning = match refresh.as_ref() {
        Some(refresh) => {
            // The copies carry the moved Message-IDs, the empty one included.
            // Not knowing those, all of the window: none of it is taken for
            // new mail, as before the moves were told apart.
            let messages = refresh.batch.messages.iter();
            let own: Vec<u32> = match &moved_ids {
                Some(ids) => messages
                    .filter(|message| ids.contains(&message.message_id.trim().to_lowercase()))
                    .map(|message| message.uid)
                    .collect(),
                None => messages.map(|message| message.uid).collect(),
            };
            crate::engine::store_refreshed_window(
                &db,
                &account,
                refresh_folder,
                &refresh.batch,
                Some(&own),
            )?;
            None
        }
        None => {
            Some("The operation completed but the mailbox refresh failed. Do not retry the write.")
        }
    };
    mail_model::mutation_result(
        json!({"ok":true,"changed":input.uids.len(),"target_folder":target,"warning":warning}),
        &db,
        &account,
        "",
        &input.folder,
        target.as_deref(),
        None,
        None,
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drafted(html: &str) -> Result<Value> {
        composed("", html, None)
    }

    #[test]
    fn a_signature_ends_the_message_as_the_composer_puts_it() {
        let signature = "<p>Ada</p><p>Room 4</p>";
        let plain = composed("Hello\n\n", "", Some(signature)).unwrap();
        assert_eq!(
            plain,
            json!({"html": "", "text": "Hello\n\nAda\nRoom 4", "attachments": []})
        );
        let rich = composed("", "<p>Hello</p>", Some(signature)).unwrap();
        assert_eq!(rich["html"], "<p>Hello</p><p></p><p>Ada</p><p>Room 4</p>");
        assert_eq!(rich["text"], "Hello\n\nAda\nRoom 4");
    }

    /// The user's own logo stays, though a client's images are refused.
    #[test]
    fn a_signature_brings_its_images() {
        let logo = r#"<img src="data:image/png;base64,iVBORw==">"#;
        let rich = composed("", "<p>Hello</p>", Some(logo)).unwrap();
        let image = &rich["attachments"][0];
        assert_eq!(image["data"], "iVBORw==");
        let id = image["inline_id"].as_str().unwrap();
        assert_eq!(
            rich["html"],
            format!(r#"<p>Hello</p><p></p><img src="cid:{id}">"#)
        );
        assert_eq!(rich["text"], "Hello");
        assert!(composed("Hello", "", Some(logo)).is_err());
    }

    #[test]
    fn draft_html_keeps_what_the_composer_does() {
        let html = r#"<h2>Plan</h2><p>See <a href="https://example.com/a?b=1&amp;c=2">the <strong>plan</strong></a></p><ol start="3"><li>One</li></ol><blockquote type="cite"><p>Earlier</p></blockquote>"#;
        let out = drafted(html).unwrap();
        assert_eq!(out["html"], html);
        let text = out["text"].as_str().unwrap();
        assert!(text.contains("Plan") && text.contains("Earlier"), "{text}");
        assert!(!text.contains('<'), "{text}");
    }

    #[test]
    fn draft_html_drops_attributes_and_unsafe_links() {
        let out = drafted(
            r#"<p onclick="x()" style="background:url(https://example.com/t)" class="a">Hi <a href="javascript:x()">one</a> <a href="/media/x">two</a></p><!-- note -->"#,
        )
        .unwrap();
        assert_eq!(out["html"], "<p>Hi <a>one</a> <a>two</a></p>");
    }

    #[test]
    fn draft_html_refuses_what_would_be_lost_or_loaded() {
        for (html, name) in [
            ("<p>a</p><script>x()</script>", "script"),
            (r#"<p>a<img src="https://example.com/t.png"></p>"#, "img"),
            ("<table><tr><td>a</td></tr></table>", "table"),
            ("<p>a</p><style>p{color:red}</style>", "style"),
            ("<p>a</p><svg><a>b</a></svg>", "svg"),
        ] {
            let err = drafted(html).unwrap_err().to_string();
            assert!(
                err.split(". Use only").next().unwrap().contains(name),
                "{err}"
            );
        }
        assert!(drafted("<p> </p>").is_err());
        assert!(drafted(&"a".repeat(MAX_DRAFT_HTML + 1)).is_err());
    }

    #[test]
    fn exact_selections_are_bounded_and_unique() {
        assert!(validate_uids(&[]).is_err());
        assert!(validate_uids(&[0]).is_err());
        assert!(validate_uids(&[1, 1]).is_err());
        assert!(validate_uids(&(1..=1001).collect::<Vec<_>>()).is_err());
        assert!(validate_uids(&[1, 4, 9]).is_ok());
    }
}
