//! quick-xml reports `&amp;`, `&#38;` and friends in text as separate
//! `Event::GeneralRef` events rather than unescaping them inside
//! `Event::Text`. Callers append [`resolve`]'s output to the surrounding text.

use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::BytesRef;

/// The text a character reference or one of XML's five predefined entities
/// stands for. Other entities would need a DTD, which none of our inputs
/// (WebDAV, autoconfig, OPML) use, so they are an error.
pub(crate) fn resolve(r: &BytesRef) -> Result<String, quick_xml::Error> {
    if let Some(ch) = r.resolve_char_ref()? {
        return Ok(ch.to_string());
    }
    resolve_predefined_entity(r)
        .map(str::to_string)
        .ok_or_else(|| {
            quick_xml::Error::Escape(quick_xml::escape::EscapeError::UnrecognizedEntity(
                0..r.len(),
                r.to_string(),
            ))
        })
}
