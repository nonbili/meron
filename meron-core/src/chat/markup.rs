//! Formatting as it is typed: `**bold**`, `_italic_`, `~~struck~~`,
//! `||hidden||`, `` `code` ``, blocks of code between lines of three backticks,
//! and where a service has them, `[words](https://…)` and lines that begin with
//! `> `. Marks in the middle of a word, as in `snake_case`, mean themselves, as
//! does one without its pair.

use std::ops::Range;

use super::model::{Content, Entity, EntityKind};

const FENCE: &str = "```";
/// What a link may lead to.
const SCHEMES: &[&str] = &["https://", "http://", "mailto:", "tel:", "tg://", "matrix:"];

/// Scripts from here on mostly don't put spaces between words.
const NO_SPACES: char = '\u{2E80}';

fn may_open_after(before: Option<char>) -> bool {
    before.is_none_or(|c| c.is_whitespace() || c >= NO_SPACES || "([{<\"'“‘«„¿¡—–*_~|".contains(c))
}

fn may_close_before(after: Option<char>) -> bool {
    after.is_none_or(|c| {
        c.is_whitespace() || c >= NO_SPACES || ")]}>\"'”’».,;:!?…—–*_~|".contains(c)
    })
}

fn mark(rest: &str) -> Option<(&'static str, EntityKind)> {
    Some(match rest.chars().next()? {
        '*' => ("**", EntityKind::Bold),
        '_' => ("_", EntityKind::Italic),
        '~' => ("~~", EntityKind::Strikethrough),
        '|' => ("||", EntityKind::Spoiler),
        _ => return None,
    })
}

/// The mark that `kind` is written between, if it is one of those.
fn mark_of(kind: &EntityKind) -> Option<&'static str> {
    ["**", "_", "~~", "||"]
        .into_iter()
        .find(|text| mark(text).is_some_and(|(_, found)| found == *kind))
}

/// A link right at the start of `rest`: how long its words are, and all of it,
/// and where it goes.
fn link(rest: &str) -> Option<(usize, usize, &str)> {
    let words = rest.strip_prefix('[')?;
    let end = words.find(['[', ']', '\n'])?;
    let to = words[end..].strip_prefix("](")?;
    if words[..end].trim().is_empty() {
        return None;
    }
    // An address can have pairs of them in it.
    let mut depth = 0;
    let close = to.char_indices().find_map(|(at, c)| {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => return Some(at),
            ')' => depth -= 1,
            _ => {}
        }
        None
    })?;
    let url = &to[..close];
    let known = SCHEMES
        .iter()
        .any(|scheme| url.len() > scheme.len() && url.starts_with(scheme));
    let plain = known && !url.contains(char::is_whitespace);
    plain.then_some((end, 1 + end + 2 + close + 1, url))
}

/// Finds the marks in a text. Places are in the text as typed.
struct Scanner<'a> {
    text: &'a str,
    /// Names, whose characters mean themselves.
    names: Vec<Range<usize>>,
    /// Whether quotes and links are to be had.
    blocks: bool,
    at: usize,
    /// What isn't part of the words.
    cuts: Vec<Range<usize>>,
    entities: Vec<Entity>,
    /// Marks that may have a second one: where the words after them begin.
    open: Vec<(usize, &'static str)>,
    /// Where the words of the link it is in end, and all of the link.
    link: Option<(usize, usize)>,
    /// Where the quote it is in begins.
    quote: Option<usize>,
}

impl Scanner<'_> {
    fn add(&mut self, start: usize, end: usize, kind: EntityKind) {
        if start < end {
            self.entities.push(Entity { start, end, kind });
        }
    }

    fn cut(&mut self, length: usize) {
        self.cuts.push(self.at..self.at + length);
        self.at += length;
    }

    fn before(&self) -> Option<char> {
        self.text[..self.at].chars().next_back()
    }

    fn run(&mut self) {
        while self.at < self.text.len() {
            if self.blocks && self.before().is_none_or(|c| c == '\n') {
                self.begin_line();
            }
            let rest = &self.text[self.at..];
            if rest.starts_with("\n\n") {
                self.open.clear();
            }
            if !self.mark() {
                self.at += rest.chars().next().map_or(0, char::len_utf8);
            }
        }
        if let Some(start) = self.quote {
            self.add(start, self.text.len(), EntityKind::Quote);
        }
    }

    fn begin_line(&mut self) {
        let rest = &self.text[self.at..];
        let empty = self.quote.is_some() && (rest.starts_with(">\n") || rest == ">");
        match (rest.starts_with("> ") || empty, self.quote) {
            (true, None) => {
                self.open.clear();
                self.cut(2);
                self.quote = Some(self.at);
            }
            (true, Some(_)) => self.cut(if empty { 1 } else { 2 }),
            (false, Some(start)) => {
                self.open.clear();
                self.add(start, self.at - 1, EntityKind::Quote);
                self.quote = None;
            }
            (false, None) => {}
        }
    }

    /// Take in what stands here, unless it is a character like others.
    fn mark(&mut self) -> bool {
        let (text, at) = (self.text, self.at);
        // What begins in the words of a link ends there.
        let until = match self.link {
            Some((end, _)) if at < end => end,
            _ => text.len(),
        };
        let rest = &text[at..until];
        let mut names = self.names.iter();
        if let Some(name) = names.find(|name| name.start == at && name.end <= until) {
            self.at = name.end;
            return true;
        }
        if let Some((end, after)) = self.link
            && at == end
        {
            self.cut(after - end);
            self.link = None;
            return true;
        }
        if rest.starts_with(FENCE) {
            return self.fence(rest);
        }
        if let Some(code) = rest.strip_prefix('`') {
            let end = code.find(['`', '\n']);
            let end = end.filter(|end| code[*end..].starts_with('`'));
            let Some(end) = end.filter(|end| !code[..*end].trim().is_empty()) else {
                return false;
            };
            self.cut(1);
            self.add(self.at, self.at + end, EntityKind::Code);
            self.at += end;
            self.cut(1);
            return true;
        }
        if rest.starts_with("https://") || rest.starts_with("http://") {
            let end = rest.find(|c: char| c.is_whitespace() || "*~|)<>\"".contains(c));
            self.at += end.unwrap_or(rest.len());
            return true;
        }
        if self.blocks
            && self.link.is_none()
            && let Some((words, all, url)) = link(rest)
        {
            self.cut(1);
            self.link = Some((self.at + words, at + all));
            let kind = EntityKind::Link { url: url.into() };
            self.add(self.at, self.at + words, kind);
            return true;
        }
        let Some((mark, kind)) = mark(rest) else {
            return false;
        };
        // More of them, or fewer, are something else.
        let same = &mark[..1];
        let length = rest.len() - rest.trim_start_matches(same).len();
        if length != mark.len() {
            self.at += length;
            return true;
        }
        let before = self.before();
        let after = text[at + length..].chars().next();
        if let Some(index) = self.open.iter().position(|(_, open)| *open == mark)
            && self.open[index].0 < at
            && before.is_some_and(|c| !c.is_whitespace())
            && may_close_before(after)
        {
            let (start, _) = self.open[index];
            // Those inside it had no second one.
            self.open.truncate(index);
            self.cuts.push(start - length..start);
            self.cut(length);
            self.add(start, at, kind);
            return true;
        }
        if may_open_after(before)
            && after.is_some_and(|c| !c.is_whitespace())
            && !self.open.iter().any(|(_, open)| *open == mark)
        {
            self.open.push((at + length, mark));
        }
        self.at += length;
        true
    }

    fn fence(&mut self, rest: &str) -> bool {
        let inner = &rest[FENCE.len()..];
        let Some(end) = inner.find(FENCE) else {
            return false;
        };
        let inner = &inner[..end];
        if inner.trim().is_empty() {
            return false;
        }
        let mut start = FENCE.len();
        let mut language = "";
        if let Some((first, _)) = inner.split_once('\n') {
            let is_name = |c: char| c.is_ascii_alphanumeric() || "+#-_.".contains(c);
            if first.chars().all(is_name) {
                language = first;
                start += first.len() + 1;
            }
        }
        let close = self.at + FENCE.len() + end;
        self.cut(start);
        let last = usize::from(inner.ends_with('\n') && close > self.at + 1);
        let kind = EntityKind::Pre {
            language: language.into(),
        };
        self.add(self.at, close - last, kind);
        self.at = close - last;
        self.cut(last + FENCE.len());
        true
    }
}

/// What was typed as a message. `kept` is formatting on it that has no marks,
/// such as mentions. `blocks` is whether there are quotes and links.
pub(crate) fn read(typed: &str, mut kept: Vec<Entity>, blocks: bool) -> Content {
    let is_mention = |entity: &&Entity| matches!(entity.kind, EntityKind::Mention { .. });
    let names = kept.iter().filter(is_mention);
    let mut scanner = Scanner {
        text: typed,
        names: names.map(|entity| entity.start..entity.end).collect(),
        blocks,
        at: 0,
        cuts: Vec::new(),
        entities: Vec::new(),
        open: Vec::new(),
        link: None,
        quote: None,
    };
    scanner.run();
    let Scanner {
        mut cuts,
        mut entities,
        ..
    } = scanner;
    // A name in code is only text.
    let is_code =
        |entity: &Entity| matches!(entity.kind, EntityKind::Code | EntityKind::Pre { .. });
    kept.retain(|name| {
        !is_mention(&name)
            || !entities
                .iter()
                .any(|code| is_code(code) && code.start <= name.start && name.end <= code.end)
    });
    entities.extend(kept);
    cuts.sort_by_key(|cut| cut.start);
    let moved = |at: usize| {
        let gone = cuts.iter().take_while(|cut| cut.start < at);
        at - gone.map(|cut| cut.end.min(at) - cut.start).sum::<usize>()
    };
    for entity in &mut entities {
        (entity.start, entity.end) = (moved(entity.start), moved(entity.end));
    }
    entities.retain(|entity| entity.start < entity.end);
    let mut text = String::new();
    let mut from = 0;
    for cut in &cuts {
        text.push_str(&typed[from..cut.start]);
        from = cut.end;
    }
    text.push_str(&typed[from..]);
    if text.trim().is_empty() {
        // Only marks, so they are what is meant.
        return Content::text(typed);
    }
    sort(&mut entities);
    Content {
        entities,
        ..Content::text(text)
    }
}

/// Outer ones first.
fn sort(entities: &mut [Entity]) {
    entities.sort_by_cached_key(|entity| {
        let kind = format!("{:?}", entity.kind);
        (entity.start, std::cmp::Reverse(entity.end), kind)
    });
}

/// The other way around, to change a message: what one would have typed, and
/// the formatting on it that has no marks. `None` for a message that can't be
/// typed this way, as with words that look like marks.
pub(crate) fn write(content: &Content, blocks: bool) -> Option<(String, Vec<Entity>)> {
    let text = &content.text;
    let mut entities = content.entities.clone();
    sort(&mut entities);
    // What goes where: ends come before beginnings, and inner ends first.
    let mut marks: Vec<(usize, bool, String)> = Vec::new();
    let mut quoted: Vec<usize> = Vec::new();
    let mut kept = Vec::new();
    for entity in &entities {
        let Entity { start, end, kind } = entity;
        let (before, after) = match kind {
            EntityKind::Code => ("`".into(), "`".to_string()),
            EntityKind::Pre { language } => (format!("{FENCE}{language}\n"), format!("\n{FENCE}")),
            EntityKind::Link { url } => ("[".into(), format!("]({url})")),
            EntityKind::Quote => {
                quoted.push(*start);
                let lines = text.get(*start..*end)?.match_indices('\n');
                quoted.extend(lines.map(|(at, _)| start + at + 1));
                continue;
            }
            kind => match mark_of(kind) {
                Some(mark) => (mark.to_string(), mark.to_string()),
                None => {
                    kept.push(entity.clone());
                    continue;
                }
            },
        };
        marks.push((*start, true, before));
        // Of those that end together the outer was put in first.
        let at = marks
            .iter()
            .position(|(at, begins, _)| at == end && !begins);
        marks.insert(at.unwrap_or(marks.len()), (*end, false, after));
    }
    marks.sort_by_key(|(at, begins, _)| (*at, *begins));
    let quotes = quoted.into_iter().map(|at| (at, true, "> ".to_string()));
    let mut all: Vec<_> = quotes.chain(marks).collect();
    all.sort_by_key(|(at, begins, mark)| (*at, *begins, mark != "> "));
    let mut typed = String::new();
    let mut from = 0;
    for (at, _, mark) in &all {
        typed.push_str(text.get(from..*at)?);
        typed.push_str(mark);
        from = *at;
    }
    typed.push_str(text.get(from..)?);
    let length = |marks: &mut dyn Iterator<Item = &(usize, bool, String)>| -> usize {
        marks.map(|(.., mark)| mark.len()).sum()
    };
    for entity in &mut kept {
        let (start, end) = (entity.start, entity.end);
        entity.start += length(&mut all.iter().filter(|(at, ..)| *at <= start));
        entity.end += length(&mut all.iter().filter(|(at, ..)| *at < end));
    }
    let again = read(&typed, kept.clone(), blocks);
    (again.text == *text && again.entities == entities).then_some((typed, kept))
}

/// Whether what looks like a name is part of an address, as in
/// `mail@ada.example.org`, or of a longer username.
fn in_address(typed: &str, start: usize, end: usize) -> bool {
    let plain = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    let mut after = typed[end..].chars();
    let joins = after.next().is_some_and(|c| ".-_".contains(c));
    let name = typed[start..end].starts_with('@');
    name && (plain(typed[..start].chars().next_back()) || joins && plain(after.next()))
}

/// Mentions of people by the names in `people`, wherever those are in `typed`.
pub(crate) fn mentions(typed: &str, people: &[(String, String)]) -> Vec<Entity> {
    let mut found: Vec<Entity> = Vec::new();
    let mut people: Vec<_> = people.iter().filter(|(name, _)| !name.is_empty()).collect();
    // One may begin with another.
    people.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
    for (name, actor) in people {
        for start in super::text::whole_words(typed, name) {
            let end = start + name.len();
            if in_address(typed, start, end) {
                continue;
            }
            if !found
                .iter()
                .any(|other| other.start < end && start < other.end)
            {
                found.push(Entity {
                    start,
                    end,
                    kind: EntityKind::Mention {
                        actor: actor.clone(),
                    },
                });
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words, and which of them are how.
    fn typed(text: &str) -> (String, Vec<(String, String)>) {
        let content = read(text, Vec::new(), true);
        let words = content.text.clone();
        let kinds = content.entities.iter().map(|entity| {
            let kind = serde_json::to_value(&entity.kind).unwrap();
            let kind = kind["type"].as_str().unwrap().to_string();
            (kind, words[entity.start..entity.end].to_string())
        });
        (content.text.clone(), kinds.collect())
    }

    fn check(text: &str, words: &str, kinds: &[(&str, &str)]) {
        let kinds: Vec<_> = kinds
            .iter()
            .map(|(kind, words)| (kind.to_string(), words.to_string()))
            .collect();
        assert_eq!(typed(text), (words.to_string(), kinds), "{text}");
    }

    #[test]
    fn marks_become_formatting() {
        check("a **b c** d", "a b c d", &[("bold", "b c")]);
        check(
            "_a_, ~~b~~",
            "a, b",
            &[("italic", "a"), ("strikethrough", "b")],
        );
        check("||a\nb||", "a\nb", &[("spoiler", "a\nb")]);
        check("**_a_ b**", "a b", &[("bold", "a b"), ("italic", "a")]);
        check("これは**重要**です", "これは重要です", &[("bold", "重要")]);
        check("run `a **b**`!", "run a **b**!", &[("code", "a **b**")]);
        check(
            "```rs\nlet a;\n\nb\n```",
            "let a;\n\nb",
            &[("pre", "let a;\n\nb")],
        );
        check("```a b```", "a b", &[("pre", "a b")]);
        check(
            "> a\n> **b**\nc",
            "a\nb\nc",
            &[("quote", "a\nb"), ("bold", "b")],
        );
        check("> a\n>\n> b", "a\n\nb", &[("quote", "a\n\nb")]);
        check(
            "see [the **big** page](https://x.org/a_(b)).",
            "see the big page.",
            &[("link", "the big page"), ("bold", "big")],
        );
        check(
            "[https://x.org](https://x.org/a) [b](https://y.org)",
            "https://x.org b",
            &[("link", "https://x.org"), ("link", "b")],
        );
        check("[`a](https://x.org) `", "`a `", &[("link", "`a")]);
        check("[```b](https://x.org) ```", "```b ```", &[("link", "```b")]);
        check("[`a`](https://x.org)", "a", &[("code", "a"), ("link", "a")]);
        check(
            "**https://x.org/_a_/b**",
            "https://x.org/_a_/b",
            &[("bold", "https://x.org/_a_/b")],
        );
    }

    #[test]
    fn what_only_looks_like_marks_stays() {
        for plain in [
            "snake_case_name",
            "__init__",
            "2 ** 3 ** 4",
            "x**2 + y**2",
            "a || b || c",
            "***",
            "****",
            "**",
            "** a **",
            "**a",
            "a**",
            "_",
            "¯\\_(ツ)_/¯",
            ">_<",
            "> ",
            "`",
            "``",
            "` `",
            "``````",
            "``` ```",
            "```",
            "[a](b)",
            "[a](javascript:x)",
            "[](https://x.org)",
            "~a~",
            "**a\n\nb**",
            "https://x.org/_a_",
            "path/_to_/it",
            ">quoted",
            "a > b",
            "[a](https://x.org",
        ] {
            let (text, kinds) = typed(plain);
            assert_eq!((&*text, kinds.len()), (plain, 0), "{plain}");
        }
        // A service without them.
        let content = read("> [a](https://x.org) **b**", Vec::new(), false);
        assert_eq!(content.text, "> [a](https://x.org) b");
    }

    #[test]
    fn a_message_can_be_typed_again() {
        for text in [
            "a **b c** d",
            "**_a_ b**",
            "_**a** b_",
            "**a _b_**",
            "> a\n> **b**\nc",
            "> a\n> \n> b",
            "```rs\nlet a;\n```",
            "```\na\n```\nb",
            "[the **big** page](https://x.org)",
            "`a`",
            "||a|| ~~b~~",
            "plain",
        ] {
            let content = read(text, Vec::new(), true);
            assert_eq!(
                write(&content, true),
                Some((text.to_string(), vec![])),
                "{text}"
            );
        }
        // Words that would change.
        assert_eq!(write(&Content::text("**a**"), true), None);
        let inside = Content {
            entities: vec![Entity {
                start: 1,
                end: 3,
                kind: EntityKind::Bold,
            }],
            ..Content::text("abcd")
        };
        assert_eq!(write(&inside, true), None);
    }

    /// Whatever is typed, and however it would be typed again.
    #[test]
    fn nothing_typed_is_too_much() {
        let parts = [
            "**",
            "_",
            "~~",
            "||",
            "`",
            "```",
            "\n",
            "\n\n",
            "> ",
            ">",
            "[",
            "](",
            ")",
            "a",
            "é",
            " ",
            "https://x.org",
            "字",
            "*",
        ];
        let mut seed: u64 = 7;
        for _ in 0..20_000 {
            let mut text = String::new();
            for _ in 0..seed % 11 + 1 {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                text.push_str(parts[(seed >> 33) as usize % parts.len()]);
            }
            let content = read(&text, Vec::new(), true);
            for Entity { start, end, .. } in &content.entities {
                assert!(content.text.get(*start..*end).is_some(), "{text:?}");
            }
            if let Some((typed, _)) = write(&content, true) {
                assert_eq!(read(&typed, Vec::new(), true), content, "{text:?}");
            }
        }
    }

    #[test]
    fn an_address_names_nobody() {
        let people = [("@ada".to_string(), "u1".to_string())];
        let typed = "info@ada.org, x@ada @ada_b @ada.b.org: _@ada_, 字@ada. @ada";
        let found: Vec<_> = mentions(typed, &people)
            .iter()
            .map(|one| one.start)
            .collect();
        let last = typed.len() - 4;
        assert_eq!(found, [typed.find("_@ada_,").unwrap() + 1, last - 6, last]);
    }

    #[test]
    fn what_has_no_marks_is_kept_where_it_was() {
        let actor = || EntityKind::Mention { actor: "u1".into() };
        let people = [("@a_b_c".to_string(), "u1".to_string())];
        let typed = "**hi @a_b_c** and @a_b_cd, `@a_b_c`";
        let content = read(typed, mentions(typed, &people), true);
        assert_eq!(content.text, "hi @a_b_c and @a_b_cd, @a_b_c");
        let mention = Entity {
            start: 3,
            end: 9,
            kind: actor(),
        };
        assert!(content.entities.contains(&mention));
        assert_eq!(content.entities.len(), 3);

        let (again, kept) = write(&content, true).unwrap();
        assert_eq!(again, typed);
        assert_eq!((kept[0].start, kept[0].end), (5, 11));
        // All of it bold, and underlined as well.
        let both = |kind| Entity {
            start: 0,
            end: 1,
            kind,
        };
        let content = Content {
            entities: vec![both(EntityKind::Bold), both(EntityKind::Underline)],
            ..Content::text("a b")
        };
        let (typed, kept) = write(&content, true).unwrap();
        assert_eq!((&*typed, kept[0].start, kept[0].end), ("**a** b", 2, 3));
    }
}
