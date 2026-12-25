//! A message for another chat, as a new one where the service doesn't forward
//! it.

use super::model::{Content, Entity, EntityKind};

/// The words of a message as they can be said in any chat, with links under
/// other words, and quotes, only where there are `blocks`.
pub fn words(content: &Content, blocks: bool) -> Content {
    let mut text = content.text.clone();
    let mut entities = content.entities.clone();
    // Somebody known in one chat needn't be in another.
    entities.retain(|entity| !matches!(entity.kind, EntityKind::Mention { .. }));
    if !blocks {
        write_links_out(&mut text, &mut entities);
        entities
            .retain(|entity| !matches!(entity.kind, EntityKind::Link { .. } | EntityKind::Quote));
    }
    Content {
        entities,
        ..Content::text(text)
    }
}

/// Put where a link goes after its words, unless they say so.
fn write_links_out(text: &mut String, entities: &mut [Entity]) {
    let mut links: Vec<_> = entities
        .iter()
        .filter_map(|entity| match &entity.kind {
            EntityKind::Link { url } => Some((entity.start, entity.end, url.clone())),
            _ => None,
        })
        .collect();
    links.sort();
    for (start, end, url) in links.into_iter().rev() {
        let Some(words) = text.get(start..end) else {
            continue;
        };
        let bare = |url: &str| {
            let url = url.split_once("://").map_or(url, |(_, rest)| rest);
            url.trim_start_matches("mailto:")
                .trim_end_matches('/')
                .to_lowercase()
        };
        if url.is_empty() || bare(words) == bare(&url) {
            continue;
        }
        let added = format!(" ({url})");
        text.insert_str(end, &added);
        for entity in entities.iter_mut() {
            if entity.start >= end {
                entity.start += added.len();
            }
            if entity.end > end {
                entity.end += added.len();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entity(start: usize, end: usize, kind: EntityKind) -> Entity {
        Entity { start, end, kind }
    }

    #[test]
    fn what_a_chat_cannot_show_is_said_in_words() {
        let link = |url: &str| EntityKind::Link { url: url.into() };
        let content = Content {
            entities: vec![
                entity(0, 34, EntityKind::Quote),
                entity(0, 4, link("https://example.org/a")),
                entity(5, 16, link("https://example.org/")),
                entity(17, 21, EntityKind::Mention { actor: "u5".into() }),
                entity(22, 26, EntityKind::Bold),
                entity(27, 34, link("mailto:b@c.org")),
            ],
            ..Content::text("here example.org @bob bold b@c.org")
        };
        let same = words(&content, true);
        assert_eq!(same.text, content.text);
        assert_eq!(same.entities.len(), 5);
        let plain = words(&content, false);
        let text = "here (https://example.org/a) example.org @bob bold b@c.org";
        assert_eq!(plain.text, text);
        let [bold] = &plain.entities[..] else {
            panic!("{:?}", plain.entities);
        };
        assert_eq!(bold.kind, EntityKind::Bold);
        assert_eq!(&plain.text[bold.start..bold.end], "bold");
    }
}
