//! The address book kept on this device, for people without a CardDAV
//! server. It answers the same `carddav.*` commands as a synced book, under
//! the reserved book id [`BOOK`], so the lists, the editor and autocomplete
//! treat it like any other. Each contact is a whole vCard, so an import keeps
//! what Meron does not show and an export gives it back unchanged.
//!
//! Not part of device sync: it moves between devices by vCard export and
//! import, or in a backup.

use super::{Card, editing::Draft};
use anyhow::{Context, Result, ensure};
use calcard::vcard::{VCard, VCardVersion};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The book id, and its account's, in `carddav.*` commands.
pub(crate) const BOOK: &str = "local";
/// Its name where a client has no translation of its own for it.
pub(crate) const NAME: &str = "Local address book";

/// The entry `carddav.accounts` lists it as: an account holding one book
/// that is always enabled, marked `local` so clients offer no sync or
/// disconnect for it.
pub(super) fn account(db: &Connection) -> Result<Value> {
    let count: i64 = db.query_row("SELECT count(*) FROM local_contacts", [], |r| r.get(0))?;
    Ok(json!({
        "id": BOOK,
        "server": "",
        "username": "",
        "google": false,
        "local": true,
        "books": [{"id": BOOK, "name": NAME, "enabled": true, "skipped": 0, "count": count}],
    }))
}

/// Every (name, address) the book holds, for the directory and autocomplete.
pub(super) fn contacts(db: &Connection) -> Result<Vec<(String, String)>> {
    let mut stmt = db.prepare(
        "SELECT card.name, email.value FROM local_contacts card, json_each(card.emails) email
         ORDER BY card.name, email.value",
    )?;
    Ok(stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

/// A new version tag, changed by every write: the editor's guard against
/// saving over a change it has not seen.
fn new_version() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn store(db: &Connection, id: &str, vcard: &str, card: &Card) -> Result<usize> {
    Ok(db.execute(
        "INSERT INTO local_contacts(id, version, vcard, name, emails, note)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT(id) DO NOTHING",
        params![
            id,
            new_version(),
            vcard,
            card.name,
            serde_json::to_string(&card.emails)?,
            card.note,
        ],
    )?)
}

/// `carddav.createContact`, `carddav.updateContact` and
/// `carddav.deleteContact` for this book.
pub(super) fn mutate(db: &Connection, method: &str, p: &Value) -> Result<Value> {
    if method == "carddav.createContact" {
        let uid = match p["creation_id"].as_str() {
            Some(id) => uuid::Uuid::parse_str(id).context("invalid contact creation ID")?,
            None => uuid::Uuid::new_v4(),
        }
        .to_string();
        let draft = Draft::read(p)?;
        ensure!(!draft.name.is_empty(), "Enter a contact name");
        let vcard = draft.serialize(None, &uid, false)?;
        // A repeated creation (the same creation ID) adds nothing.
        store(db, &uid, &vcard, &Card::parse(&uid, "", &vcard)?)?;
        return Ok(json!({"sync_error": null}));
    }
    let id = p["contact_id"].as_str().context("missing contact_id")?;
    let expected = p["version"].as_str().context("missing contact version")?;
    let (version, raw): (String, String) = db
        .query_row(
            "SELECT version, vcard FROM local_contacts WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .context("Contact is no longer in this address book.")?;
    ensure!(
        version == expected,
        "This contact changed. Reopen it and try again."
    );
    if method == "carddav.deleteContact" {
        db.execute("DELETE FROM local_contacts WHERE id=?1", [id])?;
    } else {
        let vcard = Draft::read(p)?.serialize(Some(&raw), "", false)?;
        let card = Card::parse(id, "", &vcard)?;
        db.execute(
            "UPDATE local_contacts SET version=?2, vcard=?3, name=?4, emails=?5, note=?6 WHERE id=?1",
            params![
                id,
                new_version(),
                vcard,
                card.name,
                serde_json::to_string(&card.emails)?,
                card.note,
            ],
        )?;
    }
    Ok(json!({"sync_error": null}))
}

/// The vCards in a `.vcf` file, each from its BEGIN line to its END line,
/// and how many cards were left incomplete. Only a content line can begin or
/// end a card: a folded continuation (a line starting with a space or tab)
/// never does, whatever its text. A card inside a card is one only right after
/// an `AGENT` property (vCard 2.1), and is left out with that property, as
/// no card the book keeps holds one; any other BEGIN within a card means that
/// card lacks its END, so it is counted incomplete and the next one starts,
/// rather than taking every card after it along.
fn split(text: &str) -> (Vec<String>, usize) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut cards = Vec::new();
    let mut incomplete = 0;
    let mut current: Vec<&str> = Vec::new();
    let mut depth = 0;
    // Whether the last content line was an AGENT property, which may hold
    // a card on the lines that follow.
    let mut agent = false;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.starts_with([' ', '\t']) {
            if depth == 1 {
                current.push(line);
            }
            continue;
        }
        let upper = line.trim_end().to_ascii_uppercase();
        if upper == "BEGIN:VCARD" {
            if depth > 0 && !agent {
                incomplete += 1;
                current.clear();
                depth = 0;
            }
            if depth == 1 {
                // The AGENT line that holds this card.
                current.pop();
            }
            depth += 1;
            if depth == 1 {
                current.push(line);
            }
        } else if depth > 0 {
            if depth == 1 {
                current.push(line);
            }
            if upper == "END:VCARD" {
                depth -= 1;
                if depth == 0 {
                    let mut card = current.join("\r\n");
                    card.push_str("\r\n");
                    cards.push(card);
                    current.clear();
                }
            }
        }
        let name = upper.split([':', ';']).next().unwrap_or_default();
        agent = name.rsplit('.').next() == Some("AGENT");
    }
    if depth > 0 {
        incomplete += 1;
    }
    (cards, incomplete)
}

/// `vcard` with a `UID` line just before its (outer) END line.
fn with_uid(vcard: &str, id: &str) -> String {
    let end = vcard
        .to_ascii_uppercase()
        .rfind("END:VCARD")
        .unwrap_or(vcard.len());
    format!("{}UID:{id}\r\n{}", &vcard[..end], &vcard[end..])
}

/// A card as the book keeps it: as written when it is vCard 3.0 or 4.0, the
/// versions Meron edits in place; others (2.1) rewritten as 4.0.
fn normalize(text: &str) -> Result<String> {
    let version = text
        .lines()
        .find_map(|line| {
            let line = line.trim();
            line.get(..8)
                .filter(|head| head.eq_ignore_ascii_case("VERSION:"))
                .map(|_| line[8..].trim().to_owned())
        })
        .unwrap_or_default();
    if version == "3.0" || version == "4.0" {
        return Ok(text.to_owned());
    }
    let card = VCard::parse(text).map_err(|_| anyhow::anyhow!("invalid vCard"))?;
    let mut output = String::new();
    card.write_to(&mut output, VCardVersion::V4_0)?;
    Ok(output)
}

/// The UID a card names, if any, with its folded lines joined.
fn uid(text: &str) -> Option<String> {
    let unfolded = text
        .replace("\r\n ", "")
        .replace("\r\n\t", "")
        .replace("\n ", "")
        .replace("\n\t", "");
    unfolded.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        let name = name.split(';').next()?.rsplit('.').next()?;
        (name.eq_ignore_ascii_case("UID") && !value.trim().is_empty())
            .then(|| value.trim().to_owned())
    })
}

/// Add the contacts in a `.vcf` file. A card already here (by UID, or with
/// the same name and addresses) and one without an email address are
/// skipped: Meron lists contacts by address.
pub(super) fn import(db: &mut Connection, text: &str) -> Result<Value> {
    let tx = db.transaction()?;
    let mut known: std::collections::HashSet<(String, String)> = tx
        .prepare("SELECT name, emails FROM local_contacts")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let (cards, incomplete) = split(text);
    let (mut imported, mut skipped, mut unreadable) = (0, 0, incomplete);
    for text in cards {
        let Ok(vcard) = normalize(&text) else {
            unreadable += 1;
            continue;
        };
        let given = uid(&vcard);
        let (id, vcard) = match &given {
            Some(id) => (id.clone(), vcard),
            // Kept with a UID of its own, so an export of the book names
            // every card and comes back whole, whatever order it is read in.
            None => {
                let id = uuid::Uuid::new_v4().to_string();
                let vcard = with_uid(&vcard, &id);
                (id, vcard)
            }
        };
        let Ok(card) = Card::parse(&id, "", &vcard) else {
            unreadable += 1;
            continue;
        };
        // A card with a UID is the same card only under that UID: two can
        // share a name and addresses and still differ. Name and addresses
        // stand in only for a card without one.
        let identity = (card.name.clone(), serde_json::to_string(&card.emails)?);
        if card.emails.is_empty()
            || (given.is_none() && known.contains(&identity))
            || store(&tx, &id, &vcard, &card)? == 0
        {
            skipped += 1;
            continue;
        }
        known.insert(identity);
        imported += 1;
    }
    tx.commit()?;
    ensure!(
        imported + skipped + unreadable > 0,
        "The file holds no contacts."
    );
    Ok(json!({"imported": imported, "skipped": skipped, "unreadable": unreadable}))
}

/// The most of a `.vcf` export one answer carries, well under what a host
/// reads as one line of the sidecar's output.
const EXPORT_PAGE_BYTES: usize = 4 * 1024 * 1024;

/// Exports still being handed out, by the token their first piece gave: the
/// whole document as it was then. Only a few are kept, so one never fetched
/// to the end doesn't hold its memory for long.
static EXPORTS: std::sync::Mutex<Vec<(String, std::sync::Arc<(String, usize)>)>> =
    std::sync::Mutex::new(Vec::new());
const EXPORTS_KEPT: usize = 4;

/// The contacts as one `.vcf` document, handed out in pieces: the text from
/// byte `offset`, at most [`EXPORT_PAGE_BYTES`] (cut between characters, so
/// one large card can span pieces), with `next`, where the next piece
/// starts, while there is one. The first piece (no `digest`) reads the book
/// once; while more is to come, its `digest` names that copy, and later
/// pieces passed it come from the copy, without the book being read again.
/// Joined pieces are so always one consistent file.
pub(super) fn export(db: &Connection, offset: usize, digest: Option<&str>) -> Result<Value> {
    let snapshot = match digest {
        Some(token) => EXPORTS
            .lock()
            .unwrap()
            .iter()
            .find(|(kept, _)| kept == token)
            .map(|(_, snapshot)| snapshot.clone())
            .ok_or_else(|| anyhow::anyhow!("The export was interrupted. Export again."))?,
        None => {
            let cards = all(db)?;
            let mut vcf = String::new();
            for card in &cards {
                vcf.push_str(card.vcard.trim_end());
                vcf.push_str("\r\n");
            }
            std::sync::Arc::new((vcf, cards.len()))
        }
    };
    let (vcf, count) = &*snapshot;
    ensure!(
        offset <= vcf.len() && vcf.is_char_boundary(offset),
        "invalid export offset"
    );
    let mut end = (offset + EXPORT_PAGE_BYTES).min(vcf.len());
    while !vcf.is_char_boundary(end) {
        end -= 1;
    }
    let next = (end < vcf.len()).then_some(end);
    let token = digest
        .map(str::to_owned)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    {
        let mut kept = EXPORTS.lock().unwrap();
        kept.retain(|(old, _)| *old != token);
        // Kept only while more is to come.
        if next.is_some() {
            if kept.len() >= EXPORTS_KEPT {
                kept.remove(0);
            }
            kept.push((token.clone(), snapshot.clone()));
        }
    }
    Ok(json!({"vcf": &vcf[offset..end], "count": count, "next": next, "digest": token}))
}

/// A contact as a backup carries it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BackupContact {
    pub id: String,
    pub vcard: String,
}

pub(crate) fn all(db: &Connection) -> Result<Vec<BackupContact>> {
    let mut stmt = db.prepare("SELECT id, vcard FROM local_contacts ORDER BY name, id")?;
    Ok(stmt
        .query_map([], |r| {
            Ok(BackupContact {
                id: r.get(0)?,
                vcard: r.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

/// Restore a backup's contacts, never over one already here: restoring the
/// same file twice adds nothing, and an edit made since is kept. Returns
/// how many were added.
pub(crate) fn restore(db: &Connection, contacts: &[BackupContact]) -> Result<u32> {
    let mut added = 0;
    for contact in contacts {
        if contact.id.trim().is_empty() {
            continue;
        }
        let Ok(card) = Card::parse(&contact.id, "", &contact.vcard) else {
            continue;
        };
        added += store(db, &contact.id, &contact.vcard, &card)? as u32;
    }
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        crate::store::open_at(":memory:").unwrap()
    }

    fn create(db: &Connection, name: &str, emails: &[&str]) -> Value {
        mutate(
            db,
            "carddav.createContact",
            &json!({"name": name, "emails": emails, "note": "Met at the fair"}),
        )
        .unwrap()
    }

    #[test]
    fn contacts_are_created_edited_and_deleted() {
        let db = db();
        create(&db, "Ada Lane", &["ada@example.test"]);
        assert_eq!(
            contacts(&db).unwrap(),
            vec![("Ada Lane".to_owned(), "ada@example.test".to_owned())]
        );
        let (id, version, vcard): (String, String, String) = db
            .query_row("SELECT id, version, vcard FROM local_contacts", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert!(vcard.contains("VERSION:4.0"), "{vcard}");
        assert!(vcard.contains("NOTE:Met at the fair"), "{vcard}");
        let edit = |version: &str| {
            mutate(
                &db,
                "carddav.updateContact",
                &json!({"contact_id": id, "version": version, "name": "Ada Hall",
                        "emails": ["ada@example.test", "ada@home.example.test"]}),
            )
        };
        edit(&version).unwrap();
        // The old version no longer saves: the contact changed since.
        assert!(edit(&version).is_err());
        let (name, emails, note, version): (String, String, String, String) = db
            .query_row(
                "SELECT name, emails, note, version FROM local_contacts",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(name, "Ada Hall");
        assert_eq!(emails, r#"["ada@example.test","ada@home.example.test"]"#);
        assert_eq!(note, "Met at the fair");
        mutate(
            &db,
            "carddav.deleteContact",
            &json!({"contact_id": id, "version": version}),
        )
        .unwrap();
        assert!(contacts(&db).unwrap().is_empty());
    }

    #[test]
    fn a_repeated_creation_adds_one_contact() {
        let db = db();
        let p = json!({"name": "Ben Hall", "emails": ["ben@example.test"],
                       "creation_id": "0f8fad5b-d9cb-469f-a165-70867728950e"});
        mutate(&db, "carddav.createContact", &p).unwrap();
        mutate(&db, "carddav.createContact", &p).unwrap();
        assert_eq!(contacts(&db).unwrap().len(), 1);
    }

    #[test]
    fn import_keeps_cards_whole_and_skips_what_it_cannot_list() {
        let mut db = db();
        let file = concat!(
            "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:cora-1\r\nFN:Cora Fixture\r\n",
            "TEL;TYPE=WORK:+1-202-555-0100\r\nEMAIL:cora@example.test\r\nEND:VCARD\r\n",
            "BEGIN:VCARD\nVERSION:4.0\nFN:Dan Example\nEMAIL:dan@example.test\nEND:VCARD\n",
            "BEGIN:VCARD\r\nVERSION:2.1\r\nN:Kis;Éva\r\nFN:Éva Kis\r\nEMAIL;INTERNET:eva@example.test\r\nEND:VCARD\r\n",
            "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:No Address\r\nTEL:+1-202-555-0199\r\nEND:VCARD\r\n",
        );
        assert_eq!(
            import(&mut db, file).unwrap(),
            json!({"imported": 3, "skipped": 1, "unreadable": 0})
        );
        // Importing the same file again adds nothing.
        assert_eq!(
            import(&mut db, file).unwrap(),
            json!({"imported": 0, "skipped": 4, "unreadable": 0})
        );
        let mut names: Vec<_> = contacts(&db).unwrap().into_iter().map(|c| c.1).collect();
        names.sort();
        assert_eq!(
            names,
            ["cora@example.test", "dan@example.test", "eva@example.test"]
        );
        let cora: String = db
            .query_row(
                "SELECT vcard FROM local_contacts WHERE id='cora-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(cora.contains("TEL;TYPE=WORK:+1-202-555-0100"), "{cora}");
        // The 2.1 card was rewritten so it can be edited.
        let eva: String = db
            .query_row(
                "SELECT vcard FROM local_contacts WHERE name='Éva Kis'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(eva.contains("VERSION:4.0"), "{eva}");
        let exported = export(&db, 0, None).unwrap();
        assert_eq!(exported["count"], 3);
        assert_eq!(exported["next"], Value::Null);
        let mut again = crate::store::open_at(":memory:").unwrap();
        assert_eq!(
            import(&mut again, exported["vcf"].as_str().unwrap()).unwrap()["imported"],
            3
        );
        assert!(import(&mut db, "not a vcard").is_err());
    }

    #[test]
    fn cards_imported_without_a_uid_export_with_one() {
        let mut db = db();
        // The same name and address, first without a UID, then with one:
        // both kept, and an export of them, in whatever order, comes back
        // as both.
        let bare = "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Ada Lane\r\nEMAIL:ada@example.test\r\nNOTE:home\r\nEND:VCARD\r\n";
        let named = "BEGIN:VCARD\r\nVERSION:4.0\r\nUID:ada-work\r\nFN:Ada Lane\r\nEMAIL:ada@example.test\r\nNOTE:work\r\nEND:VCARD\r\n";
        assert_eq!(import(&mut db, bare).unwrap()["imported"], 1);
        assert_eq!(import(&mut db, named).unwrap()["imported"], 1);
        let exported = export(&db, 0, None).unwrap()["vcf"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut again = crate::store::open_at(":memory:").unwrap();
        assert_eq!(import(&mut again, &exported).unwrap()["imported"], 2);
        // And importing the export where it came from adds nothing.
        assert_eq!(import(&mut db, &exported).unwrap()["skipped"], 2);
    }

    #[test]
    fn import_carries_on_after_a_card_without_its_end() {
        let mut db = db();
        let file = concat!(
            // No END: counted, and the card after it still comes in.
            "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Broken Card\r\nEMAIL:broken@example.test\r\n",
            "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Ada Lane\r\nEMAIL:ada@example.test\r\nEND:VCARD\r\n",
            // A 2.1 AGENT holds a card of its own, which is part of this one.
            "BEGIN:VCARD\r\nVERSION:2.1\r\nFN:Cora Fixture\r\nEMAIL:cora@example.test\r\nAGENT:\r\n",
            "BEGIN:VCARD\r\nVERSION:2.1\r\nFN:Assistant\r\nEND:VCARD\r\nTEL:+1-202-555-0142\r\nEND:VCARD\r\n",
            "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Dan Example\r\nEMAIL:dan@example.test\r\nEND:VCARD\r\n",
            // Cut off at the end of the file.
            "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Cut Off\r\n",
        );
        assert_eq!(
            import(&mut db, file).unwrap(),
            json!({"imported": 3, "skipped": 0, "unreadable": 2})
        );
        // The agent is left out, and the card keeps what follows it.
        let cora: String = db
            .query_row(
                "SELECT vcard FROM local_contacts WHERE name='Cora Fixture'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(cora.contains("+1-202-555-0142"), "{cora}");
        assert!(!cora.contains("Assistant"), "{cora}");
    }

    #[test]
    fn import_keeps_cards_with_their_own_uids_apart() {
        let mut db = db();
        // Same name and address, different cards: both stay, as they do
        // when exported from a book that holds both.
        let file = concat!(
            "BEGIN:VCARD\r\nVERSION:4.0\r\nUID:ada-home\r\nFN:Ada Lane\r\n",
            "EMAIL:ada@example.test\r\nNOTE:home\r\nEND:VCARD\r\n",
            "BEGIN:VCARD\r\nVERSION:4.0\r\nUID:ada-work\r\nFN:Ada Lane\r\n",
            "EMAIL:ada@example.test\r\nNOTE:work\r\nEND:VCARD\r\n",
        );
        assert_eq!(import(&mut db, file).unwrap()["imported"], 2);
        // Without a UID, name and address are all there is to match on.
        let bare =
            "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Ada Lane\r\nEMAIL:ada@example.test\r\nEND:VCARD\r\n";
        assert_eq!(import(&mut db, bare).unwrap()["skipped"], 1);
    }

    #[test]
    fn import_finds_cards_after_a_bom_and_ignores_delimiters_in_folded_lines() {
        let mut db = db();
        let file = concat!(
            "\u{feff}BEGIN:VCARD\r\nVERSION:4.0\r\nUID:a-very-long-uid-shared-prefix-\r\n one\r\n",
            "FN:Ada Lane\r\nNOTE:Folded note that goes on\r\n END:VCARD\r\n",
            "EMAIL:ada@example.test\r\nEND:VCARD\r\n",
            "BEGIN:VCARD\r\nVERSION:4.0\r\nUID:a-very-long-uid-shared-prefix-\r\n two\r\n",
            "FN:Ada Lane\r\nEMAIL:ada@work.example.test\r\nEND:VCARD\r\n",
        );
        assert_eq!(
            import(&mut db, file).unwrap(),
            json!({"imported": 2, "skipped": 0, "unreadable": 0})
        );
        let ids: Vec<String> = db
            .prepare("SELECT id FROM local_contacts ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            ids,
            [
                "a-very-long-uid-shared-prefix-one",
                "a-very-long-uid-shared-prefix-two"
            ]
        );
        let note: String = db
            .query_row(
                "SELECT note FROM local_contacts WHERE id LIKE '%one'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(note, "Folded note that goes onEND:VCARD");
    }

    #[test]
    fn export_comes_in_pages_that_join_into_the_whole_file() {
        let mut db = db();
        // Cards as large as ones with photos, half a page each.
        // Larger than a piece, and multibyte, so pieces split a card and
        // must cut between characters.
        let photo = "é".repeat(EXPORT_PAGE_BYTES / 2 + 7);
        let file: String = ["Ada Lane", "Ben Hall", "Cora Fixture"]
            .iter()
            .enumerate()
            .map(|(i, name)| {
                format!(
                    "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:{name}\r\nX-DATA:{photo}\r\nEMAIL:p{i}@example.test\r\nEND:VCARD\r\n"
                )
            })
            .collect();
        assert_eq!(import(&mut db, &file).unwrap()["imported"], 3);
        let first = export(&db, 0, None).unwrap();
        assert_eq!(first["count"], 3);
        let digest = first["digest"].as_str().unwrap().to_owned();
        let mut pages = vec![first["vcf"].as_str().unwrap().to_owned()];
        let mut offset = first["next"].as_u64().unwrap() as usize;
        // A change once the export began is not joined in: the rest comes
        // from the book as the first piece found it.
        let (id, version): (String, String) = db
            .query_row("SELECT id, version FROM local_contacts LIMIT 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        mutate(
            &db,
            "carddav.deleteContact",
            &json!({"contact_id": id, "version": version}),
        )
        .unwrap();
        loop {
            let page = export(&db, offset, Some(&digest)).unwrap();
            assert_eq!(page["count"], 3);
            pages.push(page["vcf"].as_str().unwrap().to_owned());
            match page["next"].as_u64() {
                Some(next) => offset = next as usize,
                None => break,
            }
        }
        assert!(pages.len() > 1);
        assert!(pages.iter().all(|page| page.len() <= EXPORT_PAGE_BYTES));
        let mut again = crate::store::open_at(":memory:").unwrap();
        assert_eq!(import(&mut again, &pages.concat()).unwrap()["imported"], 3);
        // Once the last piece is out, the copy is gone.
        assert!(export(&db, 0, Some(&digest)).is_err());
    }

    #[test]
    fn backups_restore_without_overwriting() {
        let db = db();
        create(&db, "Ada Lane", &["ada@example.test"]);
        let saved = all(&db).unwrap();
        let other = crate::store::open_at(":memory:").unwrap();
        assert_eq!(restore(&other, &saved).unwrap(), 1);
        assert_eq!(restore(&other, &saved).unwrap(), 0);
        assert_eq!(contacts(&other).unwrap(), contacts(&db).unwrap());
    }
}
