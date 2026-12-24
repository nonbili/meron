//! Entity offsets. Meron counts UTF-8 bytes; services mostly count UTF-16
//! units, as their first clients did.

use super::model::{Content, Entity, EntityKind};

/// The byte range of `text` covering `length` UTF-16 units from `offset`.
/// `None` when either end is outside the text or inside a character.
pub fn utf16_range(text: &str, offset: usize, length: usize) -> Option<(usize, usize)> {
    let end = offset.checked_add(length)?;
    Some((utf16_to_byte(text, offset)?, utf16_to_byte(text, end)?))
}

fn utf16_to_byte(text: &str, target: usize) -> Option<usize> {
    let mut units = 0;
    for (byte, c) in text.char_indices() {
        if units >= target {
            return (units == target).then_some(byte);
        }
        units += c.len_utf16();
    }
    (units == target).then_some(text.len())
}

/// The UTF-16 `(offset, length)` of the byte range `start..end`.
pub fn to_utf16(text: &str, start: usize, end: usize) -> Option<(usize, usize)> {
    let units = |part: &str| part.encode_utf16().count();
    Some((units(text.get(..start)?), units(text.get(start..end)?)))
}

/// Drop entities that don't cover whole characters of the text, so no reader
/// has to check before slicing.
pub(crate) fn drop_invalid_entities(content: &mut Content) {
    let text = &content.text;
    content
        .entities
        .retain(|Entity { start, end, .. }| start < end && text.get(*start..*end).is_some());
}

/// Whether it makes a word with those next to it. Scripts from U+2E80 on mostly
/// don't put spaces between words.
fn in_word(c: char) -> bool {
    c.is_alphanumeric() && c < '\u{2E80}'
}

/// Words, and every other character alone, with where each begins.
fn tokens(text: &str) -> Vec<(usize, &str)> {
    let mut tokens: Vec<(usize, &str)> = Vec::new();
    let mut word = false;
    for (at, c) in text.char_indices() {
        match tokens.last_mut() {
            Some((start, token)) if word && in_word(c) => {
                *token = &text[*start..at + c.len_utf8()];
            }
            _ => tokens.push((at, &text[at..at + c.len_utf8()])),
        }
        word = in_word(c);
    }
    tokens
}

/// Bytes `old` of one text that became bytes `new` of another.
struct Hunk {
    old: std::ops::Range<usize>,
    new: std::ops::Range<usize>,
}

/// Compared word by word; texts too long for that count as changed from the
/// first difference to the last.
const MOST_COMPARED: usize = 20_000_000;

fn hunks(old: &str, new: &str) -> Vec<Hunk> {
    let (a, b) = (tokens(old), tokens(new));
    let head = a.iter().zip(&b).take_while(|(a, b)| a.1 == b.1).count();
    let tail = a[head..]
        .iter()
        .rev()
        .zip(b[head..].iter().rev())
        .take_while(|(a, b)| a.1 == b.1)
        .count();
    let (n, m) = (a.len() - head - tail, b.len() - head - tail);
    // The longest common subsequence of what is between.
    let mut same = Vec::new();
    if n * m > 0 && n * m <= MOST_COMPARED {
        let width = m + 1;
        let mut longest = vec![0u32; (n + 1) * width];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                longest[i * width + j] = if a[head + i].1 == b[head + j].1 {
                    longest[(i + 1) * width + j + 1] + 1
                } else {
                    longest[(i + 1) * width + j].max(longest[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if a[head + i].1 == b[head + j].1 {
                same.push((head + i, head + j));
                (i, j) = (i + 1, j + 1);
            } else if longest[(i + 1) * width + j] >= longest[i * width + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    same.push((head + n, head + m));
    let at = |tokens: &[(usize, &str)], text: &str, index: usize| {
        tokens.get(index).map_or(text.len(), |token| token.0)
    };
    let (mut i, mut j) = (head, head);
    let mut hunks = Vec::new();
    for (next_i, next_j) in same {
        if next_i > i || next_j > j {
            hunks.push(Hunk {
                old: at(&a, old, i)..at(&a, old, next_i),
                new: at(&b, new, j)..at(&b, new, next_j),
            });
        }
        (i, j) = (next_i + 1, next_j + 1);
    }
    hunks
}

/// Where `words` are in the text, not as part of a longer word.
pub(super) fn whole_words<'a>(text: &'a str, words: &'a str) -> impl Iterator<Item = usize> + 'a {
    let joined =
        |a: Option<char>, b: Option<char>| a.is_some_and(in_word) && b.is_some_and(in_word);
    let found = (!words.is_empty()).then(|| text.match_indices(words));
    found.into_iter().flatten().filter_map(move |(at, _)| {
        let (before, after) = (&text[..at], &text[at + words.len()..]);
        let part = joined(before.chars().next_back(), words.chars().next())
            || joined(words.chars().next_back(), after.chars().next());
        (!part).then_some(at)
    })
}

/// The formatting of `old` for the text it is edited into. What was put in
/// place of formatted words takes their looks, but not their meaning: a name
/// or an address typed over a mention or a link must not lead to the old one.
/// What hides text rather covers too much than too little.
pub(crate) fn keep_entities(old: &Content, text: &str) -> Vec<Entity> {
    let hunks = hunks(&old.text, text);
    // Where a place in the old text is now, before or after what was put there.
    let moved = |at: usize, after: bool| {
        let mut shift = 0;
        for Hunk { old, new } in &hunks {
            if at < old.start || at == old.start && !after {
                break;
            }
            if at < old.end {
                return if after { new.end } else { new.start };
            }
            if at == old.end && !after {
                return new.end;
            }
            shift = new.end as isize - old.end as isize;
        }
        (at as isize + shift) as usize
    };
    let mut entities = Vec::new();
    for entity in &old.entities {
        let hides = entity.kind == EntityKind::Spoiler;
        // Where a change begins right at the start, or ends right at the end,
        // it is of the entity's own words.
        let replaced = |at: usize| {
            hunks
                .iter()
                .find(|hunk| hunk.old.start < hunk.old.end && hunk.old.contains(&at))
        };
        let start = match replaced(entity.start) {
            Some(hunk) if hides || hunk.old.start == entity.start => hunk.new.start,
            _ => moved(entity.start, true),
        };
        let end = match entity.end.checked_sub(1).and_then(replaced) {
            Some(hunk) if hides || hunk.old.end == entity.end => hunk.new.end,
            Some(hunk) => hunk.new.start,
            None => moved(entity.end, false),
        };
        let was = old.text.get(entity.start..entity.end).unwrap_or_default();
        let now = text.get(start..end).unwrap_or_default();
        if hides && !now.contains(was.trim()) {
            // Moved, perhaps: hidden wherever it is now.
            entities.extend(whole_words(text, was.trim()).map(|start| Entity {
                start,
                end: start + was.trim().len(),
                kind: entity.kind.clone(),
            }));
        }
        if start >= end {
            continue;
        }
        let leads = matches!(
            entity.kind,
            EntityKind::Mention { .. } | EntityKind::Link { .. }
        );
        if !leads || now == was {
            entities.push(Entity {
                start,
                end,
                kind: entity.kind.clone(),
            });
        }
    }
    entities
}

/// The text with what spoilers hide made unreadable, for where it can't be
/// uncovered.
pub(crate) fn masked(content: &Content) -> String {
    let hidden = |at: usize| {
        content.entities.iter().any(|entity| {
            entity.kind == EntityKind::Spoiler && (entity.start..entity.end).contains(&at)
        })
    };
    content
        .text
        .char_indices()
        .map(|(at, c)| match hidden(at) && !c.is_whitespace() {
            true => '▒',
            false => c,
        })
        .collect()
}

fn is_page(url: &str) -> bool {
    ["https://", "http://"].iter().any(|start| {
        let begins = url.get(..start.len());
        begins.is_some_and(|begins| begins.eq_ignore_ascii_case(start))
    })
}

/// The web pages a message can be seen to lead to, in order: not those that are
/// hidden, or part of some code.
pub(crate) fn links(content: &Content) -> Vec<String> {
    let overlaps = |start: usize, end: usize, is: fn(&EntityKind) -> bool| {
        let mut entities = content.entities.iter();
        entities.any(|entity| is(&entity.kind) && entity.start < end && start < entity.end)
    };
    let hides = |kind: &EntityKind| {
        matches!(
            kind,
            EntityKind::Spoiler | EntityKind::Code | EntityKind::Pre { .. }
        )
    };
    let leads = |kind: &EntityKind| matches!(kind, EntityKind::Link { .. });
    let written = crate::linkify::bare_urls(&content.text);
    let written = written.into_iter().map(|(at, url)| (at.start, at.end, url));
    // The words of a link can be an address too, and it leads elsewhere.
    let written = written.filter(|(start, end, _)| !overlaps(*start, *end, leads));
    let marked = content.entities.iter().filter_map(|entity| {
        let EntityKind::Link { url } = &entity.kind else {
            return None;
        };
        is_page(url).then(|| (entity.start, entity.end, url.clone()))
    });
    let mut links: Vec<_> = marked
        .chain(written)
        .filter(|(start, end, _)| !overlaps(*start, *end, hides))
        .collect();
    links.sort_by_key(|(start, ..)| *start);
    links.into_iter().map(|(.., url)| url).collect()
}

/// The first web page a message leads to.
pub(crate) fn first_link(content: &Content) -> Option<String> {
    links(content).into_iter().next()
}

/// Whether a message has this link in it. What one is said to lead to may be
/// the sender's word, and mustn't be about another.
pub(crate) fn has_link(content: &Content, url: &str) -> bool {
    // The address of a whole site is the same with a slash at its end.
    let whole = |url: &str| {
        let host = url.split_once("://").map_or("", |(_, host)| host);
        match host.contains(['/', '?', '#']) {
            true => url.to_string(),
            false => format!("{url}/"),
        }
    };
    is_page(url) && links(content).iter().any(|link| whole(link) == whole(url))
}

/// The link in a message whose preview is still to be found.
pub(crate) fn link_to_look_up(content: &Content) -> Option<String> {
    match &content.preview {
        _ if !content.media.is_empty() => None,
        Some(preview) if preview.pending => Some(preview.url.clone()),
        Some(_) => None,
        None => first_link(content),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_offsets_convert_around_emoji_and_cjk() {
        let text = "a😀日本b";
        // UTF-16: a=0, 😀=1..3, 日=3, 本=4, b=5
        let (start, end) = utf16_range(text, 1, 2).unwrap();
        assert_eq!(&text[start..end], "😀");
        let (start, end) = utf16_range(text, 3, 2).unwrap();
        assert_eq!(&text[start..end], "日本");
        assert_eq!(to_utf16(text, start, end), Some((3, 2)));
        let (start, end) = utf16_range(text, 5, 1).unwrap();
        assert_eq!(&text[start..end], "b");
    }

    /// `text` with the bracketed parts formatted.
    fn marked(text: &str, kind: EntityKind) -> Content {
        let mut content = Content::default();
        let mut start = 0;
        for c in text.chars() {
            match c {
                '[' => start = content.text.len(),
                ']' => content.entities.push(Entity {
                    start,
                    end: content.text.len(),
                    kind: kind.clone(),
                }),
                c => content.text.push(c),
            }
        }
        content
    }

    #[test]
    fn an_edit_keeps_the_formatting_around_it() {
        let (bold, spoiler) = (EntityKind::Bold, EntityKind::Spoiler);
        let link = EntityKind::Link {
            url: "https://example.org/old".into(),
        };
        let mention = EntityKind::Mention { actor: "u5".into() };
        for (kind, old, new) in [
            (
                &bold,
                "[see] [tihs page] é [now]",
                "[see] [this page] é [now]",
            ),
            (&bold, "[see] [it]", "please [see] [it]"),
            (&bold, "[see] [it]", "[see] [it]!"),
            (&bold, "[see] [it]", "[see] now [it]"),
            (&bold, "a [bold] word", "a word"),
            (&bold, "[明日]会議", "[明日]の会議"),
            // Two changes with the entity between them.
            (
                &spoiler,
                "Yesterday the winner was [Alice]!",
                "Today the winner was [Alice].",
            ),
            (&spoiler, "Hello [secret] world", "Hi [secret] everyone"),
            (&spoiler, "it was [Alice]", "it was [Bob]"),
            (&spoiler, "so [it was] her", "so [he did] her"),
            (&spoiler, "so [he] did", "so [she] did"),
            (&link, "see [Project Alpha]", "see Project Beta"),
            (&link, "see [Alice profile]", "see Bob profile"),
            (&link, "on [the wiki]", "see it on [the wiki] today"),
            (&link, "on [the wiki]", "on paper"),
            (&link, "at [example.org/old]", "at example.org/new"),
            (&mention, "ask [Alice Lee] today", "do ask [Alice Lee] now"),
            (&mention, "ask [Alice] today", "ask Bob today"),
            (&mention, "ask [Alice Lee] today", "ask Alice today"),
        ] {
            let (old, new) = (marked(old, kind.clone()), marked(new, kind.clone()));
            assert_eq!(keep_entities(&old, &new.text), new.entities, "{}", new.text);
            assert_eq!(keep_entities(&old, &old.text), old.entities);
        }
        assert_eq!(keep_entities(&marked("[all]", bold), ""), []);
        // The hidden words went elsewhere.
        let old = marked("Winner: [Alice]", spoiler.clone());
        let mut moved = keep_entities(&old, "Alice: Winner");
        moved.sort_by_key(|entity| entity.start);
        assert_eq!(moved, marked("[Alice]: [Winner]", spoiler.clone()).entities);
        assert_eq!(masked(&marked("was [Al é]!", spoiler)), "was ▒▒ ▒!");
    }

    /// Whatever the change, what comes out can be sliced.
    #[test]
    fn entities_stay_on_whole_characters() {
        let texts = ["", "é", "aé b", "b aé", "日本 x", "x日", "a b a b", "b a"];
        for old in texts {
            let ends: Vec<_> = (0..=old.len())
                .filter(|i| old.is_char_boundary(*i))
                .collect();
            for (i, start) in ends.iter().enumerate() {
                for end in &ends[i + 1..] {
                    for new in texts {
                        for kind in [EntityKind::Bold, EntityKind::Spoiler] {
                            let content = Content {
                                entities: vec![Entity {
                                    start: *start,
                                    end: *end,
                                    kind,
                                }],
                                ..Content::text(old)
                            };
                            for kept in keep_entities(&content, new) {
                                assert!(new.get(kept.start..kept.end).is_some());
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn offsets_inside_a_character_or_past_the_end_are_refused() {
        assert_eq!(utf16_range("😀", 1, 1), None);
        assert_eq!(utf16_range("ab", 1, 5), None);
        assert_eq!(utf16_range("ab", usize::MAX, 2), None);
        assert_eq!(to_utf16("日", 1, 3), None);
    }

    #[test]
    fn invalid_entities_are_dropped() {
        let entity = |start, end| Entity {
            start,
            end,
            kind: EntityKind::Bold,
        };
        let mut content = Content {
            entities: vec![entity(0, 3), entity(1, 3), entity(0, 9), entity(3, 3)],
            ..Content::text("日本")
        };
        drop_invalid_entities(&mut content);
        assert_eq!(content.entities, vec![entity(0, 3)]);
    }

    #[test]
    fn the_first_link_that_shows_is_found() {
        let find = first_link;
        let plain = |text: &str| find(&Content::text(text));
        assert_eq!(
            plain("see (https://example.org/a_(b)), or http://b.example."),
            Some("https://example.org/a_(b)".into())
        );
        assert_eq!(plain("ftp://example.org and example.org"), None);
        let link = EntityKind::Link {
            url: "https://example.org/".into(),
        };
        let content = marked("[here], not https://b.example", link);
        assert_eq!(find(&content), Some("https://example.org/".into()));
        assert!(has_link(&content, "https://example.org/"));
        assert!(has_link(&content, "https://b.example"));
        assert!(!has_link(&content, "https://c.example"));
        assert!(!has_link(&content, "here"));
        // Only as a whole.
        let long = Content::text("https://a.example/?to=https://b.example/c_");
        assert!(has_link(
            &long,
            "https://a.example/?to=https://b.example/c_"
        ));
        assert!(!has_link(&long, "https://a.example/"));
        assert!(!has_link(&long, "https://b.example/c_"));
        assert!(!has_link(
            &Content::text("https://b.example/c"),
            "https://b.example/c/"
        ));
        assert!(has_link(
            &Content::text("https://b.example"),
            "https://b.example/"
        ));
        let hidden = marked("[https://example.org]", EntityKind::Spoiler);
        assert!(!has_link(&hidden, "https://example.org"));
        assert_eq!(
            plain("www.example.org]"),
            Some("https://www.example.org".into())
        );
        for hidden in [EntityKind::Spoiler, EntityKind::Code] {
            assert_eq!(find(&marked("[https://example.org]", hidden)), None);
        }
    }
}
