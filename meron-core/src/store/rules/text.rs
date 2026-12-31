//! Conditions a search can't answer: a pattern, text read without its accents,
//! a body without the quotes of a reply, attachment names. These are read here,
//! message by message, rather than through the search index.

use std::collections::BTreeSet;

use anyhow::Result;
use regex::{Regex, RegexBuilder};
use rusqlite::{Connection, params};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use super::RuleCondition;
use crate::search_query::SearchQuery;

/// Largest compiled pattern a rule may hold. Matching takes time in proportion
/// to the text whatever the pattern, but a pattern can still compile to a lot.
const PATTERN_SIZE_LIMIT: usize = 1 << 20;

/// `text` with its accents off and the letters that carry one built in spelled
/// plainly: "Łódź" reads "Lodz", "Straße" "Strasse". Case stays as it is.
///
/// Only letters change, and only into letters: a pattern read this way keeps
/// its syntax, where folding all of it would turn a full-width "．" into ".".
///
/// `one_for_one` keeps a letter that would become several as it is: a pattern
/// and its text are both read so, and `[ß]` still takes "ß" rather than turning
/// into `[ss]`.
fn fold_accents(text: &str, one_for_one: bool) -> String {
    let mut plain = String::with_capacity(text.len());
    for c in text.chars() {
        if is_combining_mark(c) {
            continue;
        }
        if !c.is_alphabetic() {
            plain.push(c);
            continue;
        }
        let letter = fold_letter(c);
        if one_for_one && letter.chars().count() != 1 {
            plain.push(c);
        } else {
            plain.push_str(&letter);
        }
    }
    // Composed again, so that what decomposes without an accent, as Hangul
    // does, reads as written.
    plain.nfc().collect()
}

/// One letter without its accent.
fn fold_letter(c: char) -> String {
    let mut plain = String::new();
    for c in std::iter::once(c).nfkd().filter(|c| !is_combining_mark(*c)) {
        match c {
            'ł' => plain.push('l'),
            'Ł' => plain.push('L'),
            'ø' => plain.push('o'),
            'Ø' => plain.push('O'),
            'đ' | 'ð' => plain.push('d'),
            'Đ' | 'Ð' => plain.push('D'),
            'ħ' => plain.push('h'),
            'Ħ' => plain.push('H'),
            'ŧ' => plain.push('t'),
            'Ŧ' => plain.push('T'),
            'ı' => plain.push('i'),
            'ß' => plain.push_str("ss"),
            'ẞ' => plain.push_str("SS"),
            'æ' => plain.push_str("ae"),
            'Æ' => plain.push_str("AE"),
            'œ' => plain.push_str("oe"),
            'Œ' => plain.push_str("OE"),
            'þ' => plain.push_str("th"),
            'Þ' => plain.push_str("TH"),
            // Nothing a letter decomposes to besides letters: it could be syntax.
            c if c.is_alphabetic() => plain.push(c),
            _ => {}
        }
    }
    plain
}

/// How a condition compares text.
enum Matcher {
    /// Every group has one of its needles in the text, lowercased.
    Contains(Vec<Vec<String>>),
    Pattern(Regex),
}

impl Matcher {
    fn new(condition: &RuleCondition) -> Result<Self> {
        let accents = |text: &str| {
            if condition.ignore_accents {
                fold_accents(text, condition.regex)
            } else {
                text.to_string()
            }
        };
        if condition.regex {
            let pattern = accents(&condition.value);
            // All accents, it would be no pattern at all, and match everything.
            anyhow::ensure!(
                !pattern.trim().is_empty(),
                "a rule's pattern is invalid: it is empty without its accents"
            );
            return Ok(Matcher::Pattern(compile(&pattern)?));
        }
        let groups = match condition.field.as_str() {
            "from" | "to" | "participant" | "subject" => {
                let query = SearchQuery::parse(&condition.query());
                match condition.field.as_str() {
                    "from" | "participant" => query.from,
                    "to" => query.to,
                    _ => query.subject,
                }
            }
            "attachment_name" => vec![
                condition
                    .value
                    .split(',')
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_string)
                    .collect(),
            ],
            _ => vec![vec![condition.value.trim().to_string()]],
        };
        let groups: Vec<Vec<String>> = groups
            .into_iter()
            .map(|group| {
                group
                    .iter()
                    .map(|needle| accents(needle).to_lowercase())
                    .filter(|needle| !needle.trim().is_empty())
                    .collect()
            })
            .collect();
        // Text that is all accents says nothing, and negated would take all mail.
        anyhow::ensure!(
            !groups.is_empty() && groups.iter().all(|group| !group.is_empty()),
            "a rule's condition is empty without its accents"
        );
        Ok(Matcher::Contains(groups))
    }

    /// Whether this holds for a message whose field reads as `texts`, any of
    /// which may carry what it looks for.
    fn matches(&self, texts: &[String]) -> bool {
        match self {
            Matcher::Pattern(pattern) => texts.iter().any(|text| pattern.is_match(text)),
            Matcher::Contains(groups) => {
                let texts: Vec<String> = texts.iter().map(|text| text.to_lowercase()).collect();
                !groups.is_empty()
                    && groups.iter().all(|group| {
                        group
                            .iter()
                            .any(|needle| texts.iter().any(|text| text.contains(needle.as_str())))
                    })
            }
        }
    }
}

/// A rule's pattern, ignoring case as every other condition does.
fn compile(pattern: &str) -> Result<Regex> {
    RegexBuilder::new(pattern)
        .case_insensitive(true)
        .size_limit(PATTERN_SIZE_LIMIT)
        .build()
        .map_err(|err| anyhow::anyhow!("a rule's pattern is invalid: {err}"))
}

/// Why `condition`, read message by message, could never apply, if it couldn't.
pub(super) fn check(condition: &RuleCondition) -> Result<()> {
    Matcher::new(condition).map(|_| ())
}

/// Which of `uids` in `folder` hold `condition`, before any negation. Mail
/// whose body can't be read holds no condition on it: the caller waits for it.
pub(super) fn matching_uids(
    conn: &Connection,
    account: &str,
    folder: &str,
    condition: &RuleCondition,
    uids: &[u32],
) -> Result<BTreeSet<u32>> {
    if uids.is_empty() {
        return Ok(BTreeSet::new());
    }
    let matcher = Matcher::new(condition)?;
    let list = uids
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    // The body, by far the largest, only for a condition that reads it.
    let (body, readable) = if condition.reads_body() {
        (
            "m.body, json_extract(m.json, '$.body_html')",
            format!(" AND {}", super::super::RULE_BODY_READABLE),
        )
    } else {
        ("NULL, NULL", String::new())
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT m.uid, COALESCE(m.subject, ''), COALESCE(m.from_name, ''),
                COALESCE(m.from_addr, ''), json_extract(m.json, '$.to'),
                json_extract(m.json, '$.cc'), m.recipients, m.files, {body},
                json_extract(m.json, '$.bcc_recipients'), json_extract(m.json, '$.bcc')
         FROM messages m
         WHERE m.account = ?1 AND m.folder = ?2 AND m.uid IN ({list}){readable}"
    ))?;
    let mut rows = stmt.query(params![account, folder])?;
    let mut hits = BTreeSet::new();
    while let Some(row) = rows.next()? {
        let subject: String = row.get(1)?;
        let sender = || -> rusqlite::Result<Vec<String>> {
            let (name, addr): (String, String) = (row.get(2)?, row.get(3)?);
            let both = format!("{name} <{addr}>");
            Ok(vec![name, addr, both])
        };
        let addressees = || -> rusqlite::Result<_> {
            Ok(recipient_texts(row.get(4)?, row.get(5)?, row.get(6)?))
        };
        let mut texts: Vec<String> = match condition.field.as_str() {
            "from" => sender()?,
            "to" => addressees()?,
            // Bcc is only on mail the user sent, or was themselves sent so.
            "participant" => [
                sender()?,
                addressees()?,
                recipient_texts(
                    row.get::<_, Option<String>>(10)?
                        .or(bcc_from_text(row.get(11)?)),
                    None,
                    None,
                ),
            ]
            .concat(),
            "subject" => vec![subject],
            "attachment_name" => file_names(row.get::<_, Option<String>>(7)?),
            "body" | "subject_or_body" => {
                let body = body_text(
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, Option<String>>(9)?,
                    condition.skip_quoted,
                    &subject,
                );
                if condition.field == "subject_or_body" {
                    vec![subject, body]
                } else {
                    vec![body]
                }
            }
            _ => Vec::new(),
        };
        if condition.ignore_accents {
            texts = texts
                .iter()
                .map(|text| fold_accents(text, condition.regex))
                .collect();
        }
        if matcher.matches(&texts) {
            hits.insert(row.get(0)?);
        }
    }
    Ok(hits)
}

/// Each addressee in To and Cc as a pattern would want it on its own: the
/// address, the name, and both as a header writes them.
fn recipient_texts(to: Option<String>, cc: Option<String>, indexed: Option<String>) -> Vec<String> {
    let parse = |list: Option<String>| {
        list.and_then(|list| serde_json::from_str::<Vec<crate::imap::Recipient>>(&list).ok())
            .unwrap_or_default()
    };
    let recipients: Vec<_> = parse(to).into_iter().chain(parse(cc)).collect();
    if recipients.is_empty() {
        // Mail cached before its addressees were kept whole has their text.
        return indexed.into_iter().collect();
    }
    recipients
        .into_iter()
        .flat_map(|recipient| {
            let both = if recipient.name.is_empty() {
                recipient.addr.clone()
            } else {
                format!("{} <{}>", recipient.name, recipient.addr)
            };
            [recipient.name, recipient.addr, both]
        })
        .filter(|text| !text.is_empty())
        .collect()
}

/// The Bcc a body fetch kept as text, as the list a header fetch keeps: all
/// there is for mail whose headers were cached before that list was.
fn bcc_from_text(text: Option<String>) -> Option<String> {
    let recipients: Vec<_> = mailparse::addrparse(&text?)
        .ok()?
        .iter()
        .flat_map(|entry| match entry {
            mailparse::MailAddr::Single(info) => vec![info.clone()],
            mailparse::MailAddr::Group(group) => group.addrs.clone(),
        })
        .map(|info| crate::imap::Recipient {
            name: info.display_name.unwrap_or_default(),
            addr: info.addr,
        })
        .collect();
    serde_json::to_string(&recipients).ok()
}

fn file_names(files: Option<String>) -> Vec<String> {
    files
        .and_then(|files| serde_json::from_str::<Vec<serde_json::Value>>(&files).ok())
        .unwrap_or_default()
        .iter()
        .filter_map(|file| file["filename"].as_str().map(str::to_string))
        .filter(|name| !name.is_empty())
        .collect()
}

/// What a body condition reads: the body as opening the mail shows it, or
/// with `skip_quoted` only what the sender wrote, without the mail they
/// answered. That goes by the HTML when there is some, whose quote is marked
/// out more plainly than plain text's.
fn body_text(
    body: Option<String>,
    html: Option<String>,
    skip_quoted: bool,
    subject: &str,
) -> String {
    let forward = crate::quote::is_forward_subject(subject);
    match (body, html) {
        (_, Some(html)) if skip_quoted => crate::quote::plain_without_quotes(
            &crate::parse::render_body(&crate::quote::html_without_quotes(&html, forward)),
            forward,
        ),
        (Some(body), _) if skip_quoted => crate::quote::plain_without_quotes(&body, forward),
        (Some(body), _) => body,
        (None, html) => crate::parse::render_body(&html.unwrap_or_default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accents_read_plainly_whatever_the_language() {
        assert_eq!(
            fold_accents("Zażółć gęślą jaźń", false),
            "Zazolc gesla jazn"
        );
        assert_eq!(fold_accents("ŁÓDŹ", false), "LODZ");
        assert_eq!(
            fold_accents("Straße Øresund Æble", false),
            "Strasse Oresund AEble"
        );
        assert_eq!(fold_accents("Crème brûlée", false), "Creme brulee");
        // What has no accent reads as written.
        assert_eq!(fold_accents("한국어 日本語", false), "한국어 日本語");
        // A pattern's escapes keep their case, and only letters change.
        assert_eq!(fold_accents(r"\D\S\W", false), r"\D\S\W");
        assert_eq!(fold_accents("^．$ ①", false), "^．$ ①");
        // An accent written apart from its letter goes too.
        assert_eq!(fold_accents("Cre\u{300}me", false), "Creme");
        // A pattern and its text fold letter for letter.
        assert_eq!(fold_accents("^[ßł]$ Æ", true), "^[ßl]$ Æ");
        let pattern = RuleCondition {
            regex: true,
            ignore_accents: true,
            ..RuleCondition::new("subject", "^[ß]+ łodz$")
        };
        let Matcher::Pattern(pattern) = Matcher::new(&pattern).unwrap() else {
            panic!("not a pattern");
        };
        assert!(pattern.is_match(&fold_accents("ßß Łódź", true)));
    }

    #[test]
    fn plain_reply_drops_its_quoted_tail_and_inline_quotes() {
        let body = "Answer one\n> question two\nAnswer two\n\nOn Mon, Ann <ann@example.com> wrote:\n> invoice 42\n";
        let reply = crate::quote::plain_without_quotes(body, false);
        assert!(
            reply.contains("Answer one") && reply.contains("Answer two"),
            "{reply}"
        );
        assert!(
            !reply.contains("question two") && !reply.contains("invoice"),
            "{reply}"
        );
        assert_eq!(crate::quote::plain_without_quotes(body, true), body);
        // The sender's signature under the quote is theirs.
        let signed = "Thanks\n\nOn Mon, Ann wrote:\n> invoice 42\n\n-- \nBob, Billing Ltd\n";
        let reply = crate::quote::plain_without_quotes(signed, false);
        assert!(
            reply.contains("Thanks") && reply.contains("Billing Ltd"),
            "{reply}"
        );
        assert!(!reply.contains("invoice"), "{reply}");
    }

    #[test]
    fn html_reply_drops_its_quote() {
        let html = r#"<div>See below</div><div class="gmail_quote"><div class="gmail_attr">On Mon, Ann wrote:</div><blockquote class="gmail_quote">invoice 42</blockquote></div>"#;
        let text = body_text(None, Some(html.to_string()), true, "Re: hello");
        assert!(text.contains("See below"), "{text}");
        assert!(!text.contains("invoice"), "{text}");
        // The sender's signature under the quote is theirs.
        let signed = format!(
            r#"{html}<span class="gmail_signature_prefix">-- </span><br><div class="gmail_signature">Bob, Billing Ltd</div>"#
        );
        let text = body_text(None, Some(signed), true, "Re: hello");
        assert!(
            text.contains("Billing Ltd") && !text.contains("invoice"),
            "{text}"
        );
        // A forward that says so only in its body keeps what it passes on.
        let forward = r#"<div>FYI</div><div class="gmail_quote"><div class="gmail_attr">---------- Forwarded message ---------<br>From: Ann</div><div>the invoice</div></div>"#;
        let text = body_text(None, Some(forward.to_string()), true, "Numbers");
        assert!(text.contains("invoice"), "{text}");
        // A reply quoting an old forward deep down is still a reply.
        let reply = r#"<div>Agreed</div><div class="gmail_quote"><div class="gmail_attr">On Mon, Ann wrote:</div><blockquote>the invoice<div class="gmail_quote"><div class="gmail_attr">---------- Forwarded message ---------</div>older</div></blockquote></div>"#;
        let text = body_text(None, Some(reply.to_string()), true, "Numbers");
        assert!(!text.contains("invoice"), "{text}");
        // A plain forward that says so only in its body keeps it all.
        let plain = "See below\n\nBegin forwarded message:\n\n> the invoice\n";
        assert!(crate::quote::plain_without_quotes(plain, false).contains("invoice"));
        // Nor does saying so in a sentence.
        let prose = "I checked the forwarded message.\nOn Mon, Ann wrote:\n> the invoice\n";
        assert!(!crate::quote::plain_without_quotes(prose, false).contains("invoice"));
        // A forward keeps quotes nested in what it passes on.
        let nested = r#"<div>FYI</div><div class="gmail_quote"><div class="gmail_attr">---------- Forwarded message ---------</div><blockquote type="cite">the invoice</blockquote></div>"#;
        let text = body_text(None, Some(nested.to_string()), true, "Numbers");
        assert!(text.contains("invoice"), "{text}");
        // A divider alone doesn't make a reply a forward.
        let divider = "Agreed\n-----\nOn Mon, Ann wrote:\n> the invoice\n";
        assert!(!crate::quote::plain_without_quotes(divider, false).contains("invoice"));
        let all = body_text(None, Some(html.to_string()), false, "Re: hello");
        assert!(all.contains("invoice"), "{all}");
    }
}
