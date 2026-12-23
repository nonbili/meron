//! Formatted text: a message has its words and, apart from them, the same in
//! HTML.

use ego_tree::NodeRef;
use scraper::{Html, Node};

use crate::chat::model::{Content, Entity, EntityKind};

/// Deeper than anyone nests, and shallow enough to walk.
const DEEPEST: usize = 100;
/// Longer than an event can be.
const LONGEST: usize = 100_000;
const TO: &str = "https://matrix.to/#/";

/// The words and formatting of a message's HTML.
pub(super) fn read(html: &str) -> Option<Content> {
    if html.len() > LONGEST {
        return None;
    }
    let document = Html::parse_fragment(html);
    let mut reader = Reader::default();
    reader.children(document.tree.root(), 0, false);
    let length = reader.text.trim_end().len();
    reader.text.truncate(length);
    let mut entities = reader.entities;
    for entity in &mut entities {
        entity.end = entity.end.min(length);
        let covered = reader.text.get(entity.start..entity.end).unwrap_or("");
        entity.end -= covered.len() - covered.trim_end_matches('\n').len();
    }
    entities.retain(|entity| entity.start < entity.end);
    entities.sort_by_key(|entity| (entity.start, std::cmp::Reverse(entity.end)));
    Some(Content {
        text: reader.text,
        entities,
        ..Content::default()
    })
}

#[derive(Default)]
struct Reader {
    text: String,
    entities: Vec<Entity>,
}

impl Reader {
    fn children(&mut self, node: NodeRef<'_, Node>, depth: usize, as_is: bool) {
        if depth < DEEPEST {
            for child in node.children() {
                self.node(child, depth + 1, as_is);
            }
        }
    }

    /// Begin a line, unless one has just begun.
    fn line(&mut self) {
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.text.push('\n');
        }
    }

    fn words(&mut self, text: &str, as_is: bool) {
        if as_is {
            self.text.push_str(text);
            return;
        }
        for c in text.chars() {
            if !matches!(c, ' ' | '\n' | '\t' | '\r') {
                self.text.push(c);
            } else if !self.text.is_empty() && !self.text.ends_with([' ', '\n']) {
                self.text.push(' ');
            }
        }
    }

    fn node(&mut self, node: NodeRef<'_, Node>, depth: usize, as_is: bool) {
        let element = match node.value() {
            Node::Text(text) => return self.words(text, as_is),
            Node::Element(element) => element,
            _ => return self.children(node, depth, as_is),
        };
        let name = element.name();
        let mut kinds = Vec::new();
        let (mut block, mut inner_as_is) = (false, as_is);
        match name {
            // What is answered, for clients that don't show answers.
            "mx-reply" | "script" | "style" | "head" | "title" => return,
            "br" => return self.text.push('\n'),
            "hr" => {
                self.line();
                return self.text.push_str("———\n");
            }
            "img" => {
                let words = element.attr("alt").or(element.attr("title"));
                return self.words(words.unwrap_or_default(), as_is);
            }
            "b" | "strong" => kinds.push(EntityKind::Bold),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                block = true;
                kinds.push(EntityKind::Bold);
            }
            "i" | "em" => kinds.push(EntityKind::Italic),
            "u" | "ins" => kinds.push(EntityKind::Underline),
            "s" | "del" | "strike" => kinds.push(EntityKind::Strikethrough),
            // The one in a block names the language, and is done there.
            "code" if !as_is => {
                inner_as_is = true;
                kinds.push(EntityKind::Code);
            }
            "pre" => {
                (block, inner_as_is) = (true, true);
                kinds.push(EntityKind::Pre {
                    language: language(node).unwrap_or_default(),
                });
            }
            "blockquote" => {
                block = true;
                kinds.push(EntityKind::Quote);
            }
            "a" => kinds.extend(element.attr("href").and_then(link)),
            "p" | "div" | "ul" | "ol" | "table" | "tr" | "details" | "summary" => block = true,
            "li" => {
                self.line();
                let mark = marker(node);
                self.text.push_str(&mark);
            }
            "td" | "th" => self.words(" ", false),
            _ => {}
        }
        if element.attr("data-mx-spoiler").is_some() {
            kinds.push(EntityKind::Spoiler);
        }
        if block {
            self.line();
        }
        // The space before a word isn't part of it.
        let start = self.text.len();
        self.children(node, depth, inner_as_is);
        let end = self.text.len();
        for kind in kinds {
            self.entities.push(Entity { start, end, kind });
        }
        if block || name == "li" {
            self.line();
        }
        // Paragraphs stand apart, if something follows.
        if name == "p" && node.next_siblings().any(|next| next.value().is_element()) {
            self.text.push('\n');
        }
    }
}

fn marker(node: NodeRef<'_, Node>) -> String {
    let list = node.parent().and_then(|parent| parent.value().as_element());
    let Some(list) = list.filter(|list| list.name() == "ol") else {
        return "• ".into();
    };
    let first: i64 = list.attr("start").and_then(|n| n.parse().ok()).unwrap_or(1);
    let before = node.prev_siblings().filter(|other| {
        let other = other.value().as_element();
        other.is_some_and(|other| other.name() == "li")
    });
    format!("{}. ", first.saturating_add(before.count() as i64))
}

fn language(pre: NodeRef<'_, Node>) -> Option<String> {
    let code = pre
        .children()
        .find_map(|child| child.value().as_element())?;
    let language = code.attr("class")?.strip_prefix("language-")?;
    Some(language.to_string())
}

fn link(url: &str) -> Option<EntityKind> {
    if let Some(user) = user_of(url) {
        return Some(EntityKind::Mention { actor: user });
    }
    let schemes = [
        "https://", "http://", "mailto:", "matrix:", "ftp://", "magnet:",
    ];
    let known = schemes.iter().any(|scheme| {
        let start = url.get(..scheme.len());
        start.is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    });
    known.then(|| EntityKind::Link { url: url.into() })
}

/// Who a link to a person is to.
fn user_of(url: &str) -> Option<String> {
    let target = url.strip_prefix(TO)?.split('?').next()?;
    let target = percent_encoding::percent_decode_str(target);
    let target = target.decode_utf8().ok()?;
    (target.starts_with('@') && target.contains(':')).then(|| target.into_owned())
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The HTML for a text that has formatting, and whom it mentions.
pub(super) fn write(content: &Content) -> (Option<String>, Vec<String>) {
    let text = &content.text;
    let mut entities: Vec<_> = content.entities.iter().collect();
    entities
        .retain(|entity| entity.start < entity.end && text.get(entity.start..entity.end).is_some());
    if entities.is_empty() {
        return (None, Vec::new());
    }
    entities.sort_by_key(|entity| (entity.start, std::cmp::Reverse(entity.end)));
    let mut mentions: Vec<String> = Vec::new();
    for entity in &entities {
        if let EntityKind::Mention { actor } = &entity.kind
            && !mentions.contains(actor)
        {
            mentions.push(actor.clone());
        }
    }
    let mut edges: Vec<usize> = entities.iter().flat_map(|e| [e.start, e.end]).collect();
    edges.extend([0, text.len()]);
    edges.sort_unstable();
    edges.dedup();
    let mut html = String::new();
    let mut open: Vec<&Entity> = Vec::new();
    for (i, at) in edges.iter().enumerate() {
        // Close down to the outermost one that ends here, and open the rest
        // again: tags have to nest.
        if let Some(first) = open.iter().position(|entity| entity.end <= *at) {
            let closed = open.split_off(first);
            for entity in closed.iter().rev() {
                html.push_str(tags(&entity.kind).1);
            }
            for entity in closed.into_iter().filter(|entity| entity.end > *at) {
                html.push_str(&tags(&entity.kind).0);
                open.push(entity);
            }
        }
        for entity in entities.iter().filter(|entity| entity.start == *at) {
            html.push_str(&tags(&entity.kind).0);
            open.push(entity);
        }
        if let Some(next) = edges.get(i + 1) {
            let part = escaped(&text[*at..*next]);
            let as_is = |entity: &&Entity| matches!(entity.kind, EntityKind::Pre { .. });
            match open.iter().any(as_is) {
                true => html.push_str(&part),
                false => html.push_str(&part.replace('\n', "<br>")),
            }
        }
    }
    (Some(html), mentions)
}

fn tags(kind: &EntityKind) -> (String, &'static str) {
    let (open, close) = match kind {
        EntityKind::Bold => ("<strong>", "</strong>"),
        EntityKind::Italic => ("<em>", "</em>"),
        EntityKind::Underline => ("<u>", "</u>"),
        EntityKind::Strikethrough => ("<del>", "</del>"),
        EntityKind::Spoiler => ("<span data-mx-spoiler>", "</span>"),
        EntityKind::Code => ("<code>", "</code>"),
        EntityKind::Quote => ("<blockquote>", "</blockquote>"),
        EntityKind::Pre { language } if language.is_empty() => ("<pre><code>", "</code></pre>"),
        EntityKind::Pre { language } => {
            let open = format!("<pre><code class=\"language-{}\">", escaped(language));
            return (open, "</code></pre>");
        }
        EntityKind::Link { url } => return (format!("<a href=\"{}\">", escaped(url)), "</a>"),
        EntityKind::Mention { actor } => {
            let actor = super::http::escaped(actor);
            return (format!("<a href=\"{TO}{actor}\">"), "</a>");
        }
    };
    (open.into(), close)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(html: &str) -> (String, Vec<(String, EntityKind)>) {
        let content = read(html).unwrap();
        let text = content.text.clone();
        let entities = content.entities.into_iter();
        let entities = entities.map(|e| (text[e.start..e.end].to_string(), e.kind));
        (text.clone(), entities.collect())
    }

    #[test]
    fn html_becomes_words_and_formatting() {
        let (text, entities) = parts(
            "<mx-reply><blockquote>before</blockquote></mx-reply>\
             <p>Hello <b>big <i>world</i></b> &amp; co</p>\n<p>2nd<br>line</p>",
        );
        assert_eq!(text, "Hello big world & co\n\n2nd\nline");
        assert_eq!(
            entities,
            [
                ("big world".into(), EntityKind::Bold),
                ("world".into(), EntityKind::Italic)
            ]
        );
        let (text, entities) =
            parts("<ol start=\"3\"><li>a</li><li>b</li></ol><ul><li>c</li></ul>");
        assert_eq!((&*text, entities.len()), ("3. a\n4. b\n• c", 0));
        let (text, entities) =
            parts("<pre><code class=\"language-rs\">a\n  b\n</code></pre><code>x  y</code>");
        assert_eq!(text, "a\n  b\nx  y");
        let language = "rs".into();
        assert_eq!(entities[0], ("a\n  b".into(), EntityKind::Pre { language }));
        assert_eq!(entities[1], ("x  y".into(), EntityKind::Code));
    }

    #[test]
    fn links_are_to_pages_and_people_only() {
        let (_, entities) = parts(
            "<a href=\"https://matrix.to/#/%40alice%3Aexample.org\">Alice</a> \
             <a href=\"https://example.org\">page</a> <a href=\"javascript:x()\">no</a> \
             <span data-mx-spoiler=\"why\">psst</span>",
        );
        let actor = "@alice:example.org".into();
        let url = "https://example.org".into();
        assert_eq!(
            entities,
            [
                ("Alice".into(), EntityKind::Mention { actor }),
                ("page".into(), EntityKind::Link { url }),
                ("psst".into(), EntityKind::Spoiler)
            ]
        );
    }

    #[test]
    fn deep_nesting_is_cut_off() {
        assert!(read(&"<b>".repeat(30_000)).is_some());
    }

    #[test]
    fn formatting_survives_a_round_trip_and_nests() {
        let entity = |start, end, kind| Entity { start, end, kind };
        let content = Content {
            text: "ab <cd> ef".into(),
            entities: vec![
                entity(0, 7, EntityKind::Bold),
                entity(3, 10, EntityKind::Italic),
            ],
            ..Content::default()
        };
        let (html, mentions) = write(&content);
        assert_eq!(
            html.unwrap(),
            "<strong>ab <em>&lt;cd&gt;</em></strong><em> ef</em>"
        );
        assert!(mentions.is_empty());
        let mention = Content {
            text: "hi\nAlice".into(),
            entities: vec![entity(
                3,
                8,
                EntityKind::Mention {
                    actor: "@a:x.org".into(),
                },
            )],
            ..Content::default()
        };
        let (html, mentions) = write(&mention);
        assert_eq!(mentions, ["@a:x.org"]);
        assert_eq!(read(&html.unwrap()).unwrap(), mention);
        assert_eq!(write(&Content::text("plain")).0, None);
    }
}
