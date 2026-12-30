use crate::imap::MessageHeader;
use crate::store;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};

pub fn canon_folder(folder: &str) -> String {
    if folder.eq_ignore_ascii_case("inbox") {
        "INBOX".to_string()
    } else {
        folder.to_string()
    }
}

/// How many of a batch's arrivals are described individually in a
/// `mail.newMessages` detail. Clients post one notification per entry, and a
/// notification shade can't usefully show more than a handful; `count` still
/// reports the true size of the batch.
pub const NEW_MESSAGES_DETAIL_MAX: usize = 8;

/// The `mail.newMessages` payload for a batch of arrivals, newest first.
///
/// `from`/`subject`/`threadKey` describe the newest message and are what a
/// single-notification client (desktop) reads; `messages` carries the same
/// fields per arrival plus a body snippet, for clients that post one
/// notification per mail. Snippets come from cached bodies, so a message whose
/// body hasn't been fetched yet contributes an empty `preview` rather than
/// holding up the event. `code` is the one-time code of a verification mail
/// (see [`crate::verification_code`]), which clients offer for copying; null
/// unless the user switched detection on.
///
/// Mail in a muted conversation is left out, so that it neither notifies nor
/// counts towards what does. A batch of nothing else is described whole, as
/// `muted`: clients refresh on the event all the same.
pub fn new_messages_detail(
    conn: &Connection,
    account_id: &str,
    account_name: &str,
    folder: &str,
    muted: bool,
    headers: &[MessageHeader],
) -> Option<Value> {
    let muted_threads = store::muted_threads(conn).unwrap_or_default();
    let audible: Vec<&MessageHeader> = headers
        .iter()
        .filter(|header| !muted_threads.contains(&store::card_thread_key(header)))
        .collect();
    let muted = muted || audible.is_empty();
    let headers = if audible.is_empty() {
        headers.iter().collect()
    } else {
        audible
    };
    let latest = *headers.first()?;
    let is_inbox = folder.eq_ignore_ascii_case("INBOX");
    let detect_codes = crate::verification_code::enabled(conn);
    let messages: Vec<Value> = headers
        .iter()
        .take(NEW_MESSAGES_DETAIL_MAX)
        .map(|header| {
            // One read serves the snippet and the code search. Without a
            // cached body the subject alone is searched, which is where
            // "482913 is your code" mails put it anyway.
            let body = store::get_cached_message(conn, account_id, folder, header.uid)
                .ok()
                .flatten()
                .map(|message| message.body)
                .unwrap_or_default();
            let preview = crate::parse::preview_of(&body);
            json!({
                "uid": header.uid,
                "from": display_from(header),
                "subject": header.subject,
                // Blank when there is nothing to show, as
                // [`store::cached_body_preview`] has it.
                "preview": if preview.trim().is_empty() { "" } else { preview.as_str() },
                // A one-time code the mail carries, for a "copy code" action;
                // null for every other mail.
                "code": detect_codes
                    .then(|| crate::verification_code::detect(&header.subject, &body))
                    .flatten(),
                "threadKey": store::card_thread_key(header),
                "date": header.date,
            })
        })
        .collect();
    Some(json!({
        "account": account_id,
        "accountName": account_name,
        // The mailbox the arrivals landed in: "inbox", or the wire name of a
        // folder the user opted in to notifications. `folderName` is its
        // readable label, empty for the inbox (clients name that themselves).
        "folder": if is_inbox { "inbox" } else { folder },
        "folderName": if is_inbox { String::new() } else { crate::utf7::decode(folder) },
        "count": headers.len(),
        "muted": muted,
        // Inside the user's quiet hours: the clients sync and refresh as
        // usual but raise no OS notification. See [`crate::quiet_hours`].
        "quiet": crate::quiet_hours::active(conn),
        "from": display_from(latest),
        "subject": latest.subject,
        "preview": messages
            .first()
            .and_then(|message| message.get("preview"))
            .and_then(Value::as_str)
            .unwrap_or_default(),
        "code": messages.first().and_then(|message| message.get("code")).cloned(),
        // Branch-aware card key so a notification tap opens the exact list card
        // the grouping produced.
        "threadKey": store::card_thread_key(latest),
        "messages": messages,
    }))
}

/// Sender name for notifications, falling back to the address when the envelope
/// carries no display name.
pub fn display_from(header: &MessageHeader) -> String {
    if !header.from_name.trim().is_empty() {
        header.from_name.trim().to_string()
    } else {
        header.from_addr.trim().to_string()
    }
}

/// Gate for deleting a folder on the server. Both clients call this so the rule
/// lives in one place: special-use mailboxes are off limits (the app routes mail
/// through Inbox/Sent/Drafts/Trash/Junk/Archive, and the server keeps no copy
/// once they are gone), and that applies to anything nested under the folder
/// too, since deleting it takes the whole subtree.
pub fn check_folder_deletable(
    conn: &Connection,
    account: &str,
    folder: &str,
) -> Result<(), String> {
    check_ordinary_folder_tree(conn, account, folder, "deleted")
}

/// Gate for renaming a folder on the server: the same rule as deleting, since a
/// rename moves the whole subtree and the app would lose track of a special-use
/// mailbox the server no longer reports under the name it had.
pub fn check_folder_renamable(
    conn: &Connection,
    account: &str,
    folder: &str,
) -> Result<(), String> {
    check_ordinary_folder_tree(conn, account, folder, "renamed")
}

fn check_ordinary_folder_tree(
    conn: &Connection,
    account: &str,
    folder: &str,
    verb: &str,
) -> Result<(), String> {
    if !store::folder_exists(conn, account, folder).map_err(|err| err.to_string())? {
        return Err(format!("{folder} is not in the synchronized folder list"));
    }
    let role = store::folder_role(conn, account, folder).map_err(|err| err.to_string())?;
    if role != "folder" {
        return Err(format!("{folder} is a special folder and cannot be {verb}"));
    }
    for child in store::child_folders(conn, account, folder).map_err(|err| err.to_string())? {
        let role = store::folder_role(conn, account, &child).map_err(|err| err.to_string())?;
        if role != "folder" {
            return Err(format!("{child} is a special folder and cannot be {verb}"));
        }
    }
    Ok(())
}

/// The folders a delete of `folder` removes, deepest first: IMAP DELETE fails on
/// a mailbox that still has inferiors, so the subtree has to come off leaf-end
/// first, with `folder` itself last. Sorting by descending name length puts every
/// descendant ahead of its own parent, whatever the server's delimiter is.
pub fn folder_delete_targets(
    conn: &Connection,
    account: &str,
    folder: &str,
) -> Result<Vec<String>, String> {
    let mut targets = store::child_folders(conn, account, folder).map_err(|err| err.to_string())?;
    targets.sort_by_key(|name| std::cmp::Reverse(name.len()));
    targets.push(folder.to_string());
    Ok(targets)
}

pub fn format_thread_id(account_id: &str, folder: &str, thread_key: &str) -> String {
    if let Some(uid) = thread_key.strip_prefix("uid:") {
        return format!("{account_id}#{}#{uid}", canon_folder(folder));
    }
    let encoded = URL_SAFE_NO_PAD.encode(thread_key.as_bytes());
    format!("{account_id}#{}#t.{encoded}", canon_folder(folder))
}

/// `thread_id` (`account#folder#key`) moved to `folder`. The key is kept as is,
/// so a thread branched by subject stays that branch; re-formatting it from a
/// parsed root key would widen it to the whole conversation.
pub fn thread_id_in_folder(thread_id: &str, folder: &str) -> Option<String> {
    let (account, _) = thread_id.split_once('#')?;
    let (_, key) = thread_id.rsplit_once('#')?;
    Some(format!("{account}#{}#{key}", canon_folder(folder)))
}

/// What archiving a thread does, decided by [`archive_plan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchivePlan {
    /// Move the thread's messages from `source_folder` into the Archive
    /// folder. `in_place` when the thread is viewed in the Archive folder
    /// itself: it stays listed there, and `source_folder` is the Inbox.
    Move {
        source_folder: String,
        in_place: bool,
    },
    /// Nothing to move: a single message already in the Archive folder.
    AlreadyArchived,
}

/// The one rule for archiving a thread viewed in `folder`, on every platform.
///
/// The Archive folder can list Inbox mail too (Gmail's All Mail does), so a
/// thread can be archived while viewed there. That takes its Inbox copies,
/// found by the same thread key, out of the Inbox (on Gmail: drops the Inbox
/// label). A uid-style thread (`thread_key` empty or `uid:N`) names one message
/// by a UID that only means something in `folder`: in the Inbox it would pick
/// an unrelated message, so it is already archived instead.
pub fn archive_plan(folder: &str, thread_key: &str, archive_folder: &str) -> ArchivePlan {
    let folder = canon_folder(folder);
    if folder != canon_folder(archive_folder) {
        return ArchivePlan::Move {
            source_folder: folder,
            in_place: false,
        };
    }
    if thread_key.is_empty() || thread_key.starts_with("uid:") {
        return ArchivePlan::AlreadyArchived;
    }
    ArchivePlan::Move {
        source_folder: "INBOX".to_string(),
        in_place: true,
    }
}

/// Complete an archive reply with where the thread is now: `folder` (the
/// Archive folder) and `thread_id` there. An archive in place that found no
/// Inbox copy to move is `already_archived`, so clients can say so.
pub fn archive_result(
    mut result: Value,
    archive_folder: &str,
    archived_thread_id: &str,
    in_place: bool,
) -> Value {
    if !result.is_object() {
        result = json!({ "ok": true });
    }
    let moved = result.get("moved").and_then(Value::as_u64).unwrap_or(0);
    if in_place && moved == 0 {
        result["already_archived"] = json!(true);
    }
    result["folder"] = json!(canon_folder(archive_folder));
    result["thread_id"] = json!(archived_thread_id);
    result
}

/// The reply for [`ArchivePlan::AlreadyArchived`]: nothing moved, and the
/// thread stays where it is.
pub fn already_archived_result(archive_folder: &str, thread_id: &str) -> Value {
    archive_result(
        json!({ "ok": true, "moved": 0 }),
        archive_folder,
        thread_id,
        true,
    )
}

/// One row of a thread list: a mail thread, or on a feed account a feed (or its
/// "All" card), which leaves the mail-only fields empty.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct ThreadCard {
    pub id: String,
    pub account_id: String,
    /// The folder the card sits in; for a feed, the folder it is filed in.
    pub folder_id: String,
    /// The role of [`Self::folder_id`]. Mail only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder_role: Option<String>,
    pub thread_id: String,
    /// The thread a subject branch split off from, if this card is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_thread_id: Option<String>,
    /// The correspondent: on an outbound-only thread, the recipient. For a
    /// feed, its title and host.
    pub from_name: String,
    pub from_addr: String,
    pub to: String,
    pub subject: String,
    /// A snippet of the newest message, kept out for end-to-end encrypted
    /// mail; for a feed, its newest item.
    pub preview: String,
    pub body: String,
    /// Unix seconds of the newest message.
    pub date: i64,
    pub unread: bool,
    pub unread_count: u32,
    /// Every message in the thread, read or not.
    #[serde(skip_serializing_if = "is_zero")]
    pub message_count: u32,
    pub starred: bool,
    pub tags: Vec<String>,
    /// New mail in it raises no notification.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    pub has_draft: bool,
    pub has_attachments: bool,
    /// The thread's attachments in thread order, for the chips under the row;
    /// only messages whose body is cached are known.
    pub files: Vec<store::CardFile>,
    /// The newest message is end-to-end encrypted: the list's lock, coloured
    /// by the trust of its signature; null otherwise.
    pub encrypted: Option<crate::openpgp::keyring::Trust>,
    /// On an outbound card, the recipients beyond the one shown, for a "+N".
    pub recipient_overflow: u32,
    /// On a thread with more than one sender, each one shown, oldest first.
    pub senders: Vec<CardSender>,
    /// Senders between the first entry and the rest were left out.
    pub senders_truncated: bool,
    /// The feed's address. Feeds only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feed_url: Option<String>,
    /// The cached feed icon's media key, empty when there is none. Feeds only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feed_icon: Option<String>,
    /// Some item of the feed is starred; the feed itself is not.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub has_starred_items: bool,
    /// The "All" card of a feed account: every feed's items as one thread.
    /// Clients show their own name for it, and keep feed-only actions off it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub all_feeds: bool,
}

fn is_zero(count: &u32) -> bool {
    *count == 0
}

/// A sender a thread card names: a short name, or `me` for the account itself,
/// which the UI says in its own language.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CardSender {
    pub name: String,
    pub me: bool,
}

impl ThreadCard {
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or_default()
    }
}

pub fn thread_cards_json(
    conn: &Connection,
    account_id: &str,
    folder_id: &str,
    messages: Vec<MessageHeader>,
    draft_thread_keys: &HashSet<String>,
) -> anyhow::Result<Vec<Value>> {
    Ok(
        thread_cards_keyed(conn, account_id, folder_id, messages, draft_thread_keys)?
            .into_iter()
            .map(|(_, card)| card.to_json())
            .collect(),
    )
}

/// The cards of [`thread_cards_json`], each paired to its thread key. The key is
/// folder-independent, so callers that span folders (the starred view) can tell
/// two copies of one thread apart from two different threads.
fn thread_cards_keyed(
    conn: &Connection,
    account_id: &str,
    folder_id: &str,
    messages: Vec<MessageHeader>,
    draft_thread_keys: &HashSet<String>,
) -> anyhow::Result<Vec<(String, ThreadCard)>> {
    let mut cards = store::group_thread_cards_with_drafts(messages, folder_id, draft_thread_keys);

    // Grouping pins a card to the mailbox being read when the page holds a copy
    // there, so a Sent reply landing on top does not mint a second id for a
    // thread the list already shows (see `group_thread_cards_with_drafts`). The
    // page is a slice, though: the mailbox's own copy of an old thread can sit
    // below it, leaving the card on the folder its newest hit came from. The
    // cache has the whole mailbox, so it settles those.
    let strays: Vec<String> = cards
        .iter()
        .filter(|card| !card.header.folder.eq_ignore_ascii_case(folder_id))
        .map(|card| card.thread_key.clone())
        .collect();
    if !strays.is_empty() {
        let here = store::card_keys_in_folder(conn, account_id, folder_id, &strays)?;
        for card in &mut cards {
            if here.contains(&card.thread_key) {
                card.header.folder = folder_id.to_string();
            }
        }
    }

    // The page these cards were grouped from is a filtered, cursor-paged slice
    // of messages, so its per-card tally is not the thread size. Re-count from
    // the cached folder, bucketed by the folder each card actually sits in
    // (starred and search pages span several). The page tally stays as a floor:
    // a live IMAP page can hold messages the cache has not stored yet.
    //
    // Both lookups are keyed by (folder, key): a `uid:` key names a message by
    // (folder, uid), so on a page that spans folders `INBOX/uid:7` and
    // `Sent/uid:7` are unrelated cards under one key, and a flat map would let
    // whichever folder ran last answer for both.
    let mut counts: HashMap<(String, String), store::CardCount> = HashMap::new();
    let mut keys_by_folder: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut uids_by_folder: BTreeMap<&str, Vec<u32>> = BTreeMap::new();
    for card in &cards {
        keys_by_folder
            .entry(card.header.folder.as_str())
            .or_default()
            .push(card.thread_key.clone());
        uids_by_folder
            .entry(card.header.folder.as_str())
            .or_default()
            .push(card.header.uid);
    }
    // Same slice problem for the card's title: an unread view can hold a reply
    // while the seen message that opened the thread sits just outside the page,
    // and a title read off the slice alone would call that reply the thread's
    // start. The cache answers for the whole mailbox.
    let mut root_subjects: HashMap<(String, String), String> = HashMap::new();
    // And for who is in it: the page's newest header names one sender, but a
    // thread several people replied to should list them all.
    let mut senders: HashMap<(String, String), Vec<store::CardSender>> = HashMap::new();
    // And which files it carries, which the page's headers cannot say.
    let mut files: HashMap<(String, String), Vec<store::CardFile>> = HashMap::new();
    // Same for its tags, which any message of the thread may carry.
    let mut tags: HashMap<(String, String), Vec<String>> = HashMap::new();
    // The lock on an encrypted card, coloured by its signature's trust.
    let ring = crate::openpgp::keyring::current();
    let mut locks: HashMap<(String, u32), crate::openpgp::keyring::Trust> = HashMap::new();
    // A snippet of each card's newest message, from its cached body: the list
    // shows it after the subject, or on a line of its own.
    let mut previews: HashMap<(String, u32), String> = HashMap::new();
    for (folder, uids) in &uids_by_folder {
        previews.extend(
            store::card_previews(conn, account_id, folder, uids)?
                .into_iter()
                .map(|(uid, preview)| ((folder.to_string(), uid), preview)),
        );
    }
    for (folder, uids) in uids_by_folder {
        locks.extend(
            crate::openpgp::store::card_locks(conn, &ring, account_id, folder, &uids)?
                .into_iter()
                .map(|(uid, trust)| ((folder.to_string(), uid), trust)),
        );
    }
    for (folder, keys) in keys_by_folder {
        tags.extend(
            store::card_tags(conn, account_id, folder, &keys)?
                .into_iter()
                .map(|(key, list)| ((folder.to_string(), key), list)),
        );
        files.extend(
            store::card_attachments(conn, account_id, folder, &keys)?
                .into_iter()
                .map(|(key, list)| ((folder.to_string(), key), list)),
        );
        senders.extend(
            store::card_senders(conn, account_id, folder, &keys)?
                .into_iter()
                .map(|(key, list)| ((folder.to_string(), key), list)),
        );
        counts.extend(
            store::card_message_counts(conn, account_id, folder, &keys)?
                .into_iter()
                .map(|(key, count)| ((folder.to_string(), key), count)),
        );
        root_subjects.extend(
            store::card_root_subjects(conn, account_id, folder, &keys)?
                .into_iter()
                .map(|(key, subject)| ((folder.to_string(), key), subject)),
        );
    }

    let muted = store::muted_threads(conn)?;
    cards
        .into_iter()
        .map(|card| {
            let folder = card.header.folder.as_str();
            let counted = counts
                .get(&(folder.to_string(), card.thread_key.clone()))
                .copied()
                .unwrap_or_default();
            // Reactions come off last: the page's tally counts them as well.
            let message_count = counted
                .total
                .max(card.message_count)
                .saturating_sub(counted.reactions);
            // Cached rows win when the thread has any: every listed message is
            // cached, so the cache is the fuller view, and the page's own title
            // only stands in for a thread the cache has not stored yet.
            let subject = root_subjects
                .get(&(
                    folder.to_string(),
                    store::split_thread_key(&card.thread_key).0,
                ))
                .cloned()
                .unwrap_or_else(|| card.header.subject.clone());
            // Only a thread with more than one sender gets the list; a single
            // correspondent keeps the card identity (which names the recipient
            // on an outbound-only thread rather than "me").
            //
            // Past three, Gmail-style: the opener, then a gap, then the two who
            // wrote most recently (by their newest message, not their first, so
            // an early voice who sent the latest reply is not the one elided),
            // in the order of those messages. `senders_truncated` marks the gap
            // after the first entry.
            let list = senders
                .get(&(folder.to_string(), card.thread_key.clone()))
                .filter(|list| list.len() > 1)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let senders_truncated = list.len() > 3;
            let shown: Vec<&store::CardSender> = if senders_truncated {
                let mut rest: Vec<&store::CardSender> = list[1..].iter().collect();
                // Stable, so senders tied on date keep their first-seen order.
                rest.sort_by_key(|sender| sender.last_date);
                let mut shown = vec![&list[0]];
                shown.extend_from_slice(&rest[rest.len() - 2..]);
                shown
            } else {
                list.iter().collect()
            };
            let senders: Vec<CardSender> = shown
                .into_iter()
                .map(|sender| CardSender {
                    name: sender.name.clone(),
                    me: sender.me,
                })
                .collect();
            let files = files
                .get(&(folder.to_string(), card.thread_key.clone()))
                .map(Vec::as_slice)
                .unwrap_or_default();
            let tags = tags
                .get(&(folder.to_string(), card.thread_key.clone()))
                .map(Vec::as_slice)
                .unwrap_or_default();
            let folder_role = store::folder_role(conn, account_id, folder)?;
            let thread_id = format_thread_id(account_id, folder, &card.thread_key);
            let original_thread_id = card
                .original_thread_key
                .as_deref()
                .map(|key| format_thread_id(account_id, folder, key));
            Ok((
                card.thread_key.clone(),
                ThreadCard {
                    id: thread_id.clone(),
                    account_id: account_id.to_string(),
                    folder_id: folder.to_string(),
                    folder_role: Some(folder_role),
                    thread_id,
                    original_thread_id,
                    from_name: card.header.from_name.clone(),
                    from_addr: card.header.from_addr.clone(),
                    subject,
                    // End-to-end encrypted mail keeps its text out of the list,
                    // as its subject stays a placeholder there.
                    preview: previews
                        .get(&(folder.to_string(), card.header.uid))
                        .filter(|_| !locks.contains_key(&(folder.to_string(), card.header.uid)))
                        .cloned()
                        .unwrap_or_default(),
                    date: card.header.date,
                    unread: card.unread_count > 0,
                    unread_count: card.unread_count,
                    message_count,
                    starred: card.header.starred,
                    tags: tags.to_vec(),
                    muted: muted.contains(&card.thread_key),
                    has_draft: card.has_draft,
                    has_attachments: !files.is_empty(),
                    files: files.to_vec(),
                    encrypted: locks.get(&(folder.to_string(), card.header.uid)).copied(),
                    recipient_overflow: card.header.recipient_overflow,
                    senders,
                    senders_truncated,
                    ..Default::default()
                },
            ))
        })
        .collect()
}

/// Every starred mail message across all accounts, as ordinary thread cards.
///
/// The starred view used to emit one row per starred *message* (`id` was
/// `{thread_id}#{uid}`), which made it the only list in the app whose rows were
/// not threads — hence its own row menu, its own bulk-selection surface and a
/// `selectedStarredItem` selection model running alongside the normal one.
/// Building the same cards every other mailbox builds collapses all of that:
/// star is just another folder whose contents happen to span accounts.
///
/// Cards are grouped per (account, folder) rather than in one pass, because
/// [`store::group_thread_cards_with_drafts`] keys on the thread key alone. A
/// single pass would merge a thread starred in both Inbox and Archive into one
/// card and pin it to whichever folder happened to sort first. The per-folder
/// pass is then collapsed back to one card per thread by
/// [`starred_folder_rank`], so a thread the server files under several folders
/// is listed once, in its most specific one.
///
/// `max_threads` bounds the conversations read, not the rows: the cards are
/// what [`starred_page`] then searches, sorts and pages through, so a budget
/// spent on duplicate folder copies would cut the list short with no cursor
/// left to reach what it dropped.
pub fn starred_thread_cards(
    conn: &Connection,
    max_threads: u32,
) -> anyhow::Result<Vec<ThreadCard>> {
    let mut by_location: BTreeMap<(String, String), Vec<MessageHeader>> = BTreeMap::new();
    // The conversations the budget let through. Expanding a starred hit below
    // re-reads its whole root thread, which can carry subject branches the
    // budget stopped short of; those are a later page's rows, not this set's.
    let mut admitted: HashSet<(String, String)> = HashSet::new();
    for (account, header) in store::get_starred_all_accounts(conn, max_threads)? {
        let folder = if header.folder.is_empty() {
            "INBOX".to_string()
        } else {
            header.folder.clone()
        };
        admitted.insert((
            account.clone(),
            store::starred_thread_identity(&folder, &store::card_thread_key(&header)),
        ));
        by_location
            .entry((account, folder))
            .or_default()
            .push(header);
    }

    let mut draft_keys_by_account: HashMap<String, HashSet<String>> = HashMap::new();
    let mut cards: Vec<ThreadCard> = Vec::new();
    // Where each (account, thread key) already landed, so a second folder
    // holding the same thread replaces that card instead of adding a row.
    let mut card_slots: HashMap<(String, String), usize> = HashMap::new();
    for ((account, folder), starred_headers) in by_location {
        // A starred hit admits its whole thread into the view. Build the card
        // from every cached message in that thread so its date, unread count and
        // sender match the ordinary mailbox card rather than the particular
        // starred message that happened to admit it.
        let mut headers = Vec::new();
        let mut seen_thread_keys = HashSet::new();
        for header in starred_headers {
            // Already the `uid:<uid>` fallback when the message carried no
            // threading headers — the cache read fills that in.
            let thread_key = header.thread_key;
            if seen_thread_keys.insert(thread_key.clone()) {
                headers.extend(store::get_thread_headers(
                    conn,
                    &account,
                    &folder,
                    &thread_key,
                )?);
            }
        }
        for header in &mut headers {
            header.folder = folder.clone();
        }
        headers.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| b.uid.cmp(&a.uid)));
        let draft_thread_keys = match draft_keys_by_account.get(&account) {
            Some(keys) => keys,
            None => {
                let keys = store::draft_thread_keys(conn, &account)?;
                draft_keys_by_account.entry(account.clone()).or_insert(keys)
            }
        };
        for (thread_key, card) in
            thread_cards_keyed(conn, &account, &folder, headers, draft_thread_keys)?
        {
            // Branching can split one root thread by subject. Only branches that
            // actually contain a starred message belong in the starred view.
            if !card.starred {
                continue;
            }
            let identity = (
                account.clone(),
                store::starred_thread_identity(&folder, &thread_key),
            );
            if !admitted.contains(&identity) {
                continue;
            }
            match card_slots.entry(identity) {
                Entry::Occupied(slot) => {
                    let kept = &mut cards[*slot.get()];
                    if card_rank(&card) < card_rank(kept) {
                        *kept = card;
                    }
                }
                Entry::Vacant(slot) => {
                    slot.insert(cards.len());
                    cards.push(card);
                }
            }
        }
    }
    Ok(cards)
}

fn card_rank(card: &ThreadCard) -> u8 {
    starred_folder_rank(card.folder_role.as_deref().unwrap_or("folder"))
}

/// Which folder's copy of a thread the starred view shows when the account
/// caches the same thread in more than one — Gmail keeps every message in All
/// Mail alongside its Inbox or label copy, which would otherwise put one
/// identical row per folder in the list. Lowest rank wins: the copy in a real
/// mailbox beats the catch-all archive, and a still-inboxed thread is listed
/// where the user would look for it.
fn starred_folder_rank(role: &str) -> u8 {
    match role {
        "inbox" => 0,
        "folder" => 1,
        "sent" => 2,
        "drafts" => 3,
        "archive" => 4,
        "junk" => 5,
        "trash" => 6,
        _ => 7,
    }
}

pub fn allocate_message_id(account_id: &str, draft: bool) -> String {
    let domain = account_id
        .split_once('@')
        .map(|(_, domain)| domain)
        .filter(|domain| !domain.is_empty())
        .unwrap_or("meron");
    let prefix = if draft { "meron-draft-" } else { "meron-" };
    format!("{prefix}{}@{domain}", uuid::Uuid::new_v4().simple())
}

/// Starred mail is grouped by thread. A starred feed entry opens as an
/// individual message, with its body and link intact.
#[derive(Debug, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum StarredItem {
    Mail(Box<ThreadCard>),
    Feed(Box<crate::thread_read::ThreadMessage>),
}

impl StarredItem {
    fn key(&self) -> (i64, &str) {
        match self {
            Self::Mail(m) => (m.date, &m.id),
            Self::Feed(m) => (m.date, &m.id),
        }
    }

    fn matches(&self, query: &str, unread: bool, attachments: bool) -> bool {
        let (is_unread, has_files, fields) = match self {
            Self::Mail(m) => (
                m.unread,
                m.has_attachments,
                [
                    &m.subject,
                    &m.preview,
                    &m.from_name,
                    &m.from_addr,
                    &m.account_id,
                    &m.folder_id,
                ],
            ),
            Self::Feed(m) => (
                m.unread,
                m.has_attachments,
                [
                    &m.subject,
                    &m.preview,
                    &m.from_name,
                    &m.from_addr,
                    &m.account_id,
                    &m.folder_id,
                ],
            ),
        };
        (!unread || is_unread)
            && (!attachments || has_files)
            && (query.is_empty()
                || fields
                    .iter()
                    .any(|value| value.to_lowercase().contains(query)))
    }
}

#[derive(Debug, Default, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StarredPage {
    pub items: Vec<StarredItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

pub fn starred_items(
    cards: Vec<ThreadCard>,
    feeds: Vec<crate::thread_read::ThreadMessage>,
) -> Vec<StarredItem> {
    cards
        .into_iter()
        .map(|card| StarredItem::Mail(Box::new(card)))
        .chain(
            feeds
                .into_iter()
                .map(|feed| StarredItem::Feed(Box::new(feed))),
        )
        .collect()
}

pub fn starred_page(
    mut items: Vec<StarredItem>,
    query: &str,
    filter: &str,
    attachments_only: bool,
    limit: usize,
    before_cursor: Option<&str>,
) -> StarredPage {
    let unread = filter.eq_ignore_ascii_case("unread");
    let query = query.trim().to_lowercase();
    items.retain(|item| item.matches(&query, unread, attachments_only));
    items.sort_by(|a, b| b.key().cmp(&a.key()));
    let start = before_cursor
        .and_then(decode_starred_cursor)
        .and_then(|(date, id)| {
            items
                .iter()
                .position(|item| item.key() == (date, id.as_str()))
        })
        .map(|index| index + 1)
        .unwrap_or_default();
    let more = items.len() - start > limit;
    let items: Vec<_> = items.into_iter().skip(start).take(limit).collect();
    let next_cursor = items.last().filter(|_| more).map(|item| {
        let (date, id) = item.key();
        encode_starred_cursor(date, id)
    });
    StarredPage { items, next_cursor }
}

/// A folder, as mobile's folder lists (and the sidecar's own
/// `folders.list`) answer it: `name` is the wire name and `display_name` the
/// name to show. The desktop and web frontends read `Folder` instead, the
/// same folder with other meanings: its `name` is the name to show.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FolderItem {
    /// What every other command names the folder by: its wire name.
    pub id: String,
    pub account_id: String,
    /// The wire name: what SELECT, sync and cached rows address the mailbox
    /// by, modified UTF-7 when the server speaks it. A feed folder's is its id.
    pub name: String,
    /// The name to show: `name` decoded, or a feed Inbox's own name.
    pub display_name: String,
    /// `inbox`, `sent`, `drafts`, `trash`, `junk`, `archive`, `all` or
    /// `folder`.
    pub role: String,
    /// The RFC 6154 role the server advertises, when it does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub special_use: Option<String>,
    /// The hierarchy separator the server reported, empty for none.
    pub delimiter: String,
    pub unread: u32,
    /// The user opted this folder in to live sync and new-mail notifications.
    pub notify: bool,
    /// Mobile: opted in and holding one of the account's IMAP IDLE slots.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify_live: Option<bool>,
}

/// An account's folders, as mobile reads them; the desktop and web
/// frontends read `Folders`, of `Folder`s.
#[derive(Debug, Default, serde::Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FolderList {
    pub folders: Vec<FolderItem>,
}

impl FolderItem {
    /// A mail folder as the store keeps it.
    pub fn mail(account_id: &str, folder: crate::imap::Folder) -> Self {
        let display_name = if folder.display_name.is_empty() {
            folder.name.clone()
        } else {
            folder.display_name
        };
        Self {
            id: folder.name.clone(),
            account_id: account_id.to_string(),
            name: folder.name,
            display_name,
            role: folder.role,
            special_use: folder.special_use,
            delimiter: folder.delimiter.unwrap_or_default(),
            unread: folder.unread,
            notify: folder.notify,
            notify_live: None,
        }
    }

    /// A feed account's folder, as [`crate::rss::folders`] lists it.
    pub fn feed(folder: &Value) -> Self {
        let text = |key: &str| folder[key].as_str().unwrap_or_default().to_string();
        Self {
            id: text("id"),
            account_id: text("account_id"),
            name: text("id"),
            display_name: text("name"),
            role: text("role"),
            unread: folder["unread"]
                .as_u64()
                .and_then(|unread| u32::try_from(unread).ok())
                .unwrap_or_default(),
            ..Default::default()
        }
    }
}

/// The unread counts of the folders an action changed, so clients refresh
/// their badges: written into an action's result, whatever else it carries.
#[derive(Debug, Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct UnreadCounts {
    /// Unread messages by account id, then folder.
    pub folder_unreads: BTreeMap<String, BTreeMap<String, u32>>,
    /// The same counts as a list, in the order the folders were touched.
    pub folder_counts: Vec<FolderCount>,
}

/// One folder's unread count after an action.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FolderCount {
    pub account_id: String,
    pub folder_id: String,
    pub unread: u32,
}

impl UnreadCounts {
    /// The counts an action result already carries; none when it has none.
    pub fn of(result: &Value) -> Self {
        Self {
            folder_unreads: serde_json::from_value(result["folder_unreads"].clone())
                .unwrap_or_default(),
            folder_counts: serde_json::from_value(result["folder_counts"].clone())
                .unwrap_or_default(),
        }
    }

    pub fn has(&self, account_id: &str, folder: &str) -> bool {
        self.folder_unreads
            .get(account_id)
            .is_some_and(|folders| folders.contains_key(folder))
    }

    /// Record `folder`'s count, replacing one recorded before.
    pub fn add(&mut self, account_id: &str, folder: &str, unread: u32) {
        self.folder_unreads
            .entry(account_id.to_string())
            .or_default()
            .insert(folder.to_string(), unread);
        self.folder_counts
            .retain(|count| !(count.account_id == account_id && count.folder_id == folder));
        self.folder_counts.push(FolderCount {
            account_id: account_id.to_string(),
            folder_id: folder.to_string(),
            unread,
        });
    }

    /// Add every count `other` records.
    pub fn absorb(&mut self, other: Self) {
        for count in other.folder_counts {
            self.add(&count.account_id, &count.folder_id, count.unread);
        }
        for (account, folders) in other.folder_unreads {
            for (folder, unread) in folders {
                if !self.has(&account, &folder) {
                    self.add(&account, &folder, unread);
                }
            }
        }
    }

    /// Write these counts into an action's `result`.
    pub fn write(&self, result: &mut Value) {
        if !result.is_object() {
            *result = json!({});
        }
        result["folder_unreads"] = json!(self.folder_unreads);
        result["folder_counts"] = json!(self.folder_counts);
    }
}

pub fn mutation_result(
    mut result: Value,
    conn: &Connection,
    account_id: &str,
    thread_id: &str,
    source_folder: &str,
    target_folder: Option<&str>,
    unread: Option<bool>,
    starred: Option<bool>,
    removed: bool,
) -> anyhow::Result<Value> {
    let mut counts = UnreadCounts::of(&result);
    let mut seen_folders = std::collections::HashSet::new();
    for folder in std::iter::once(source_folder)
        .chain(target_folder)
        .filter(|folder| seen_folders.insert(*folder))
    {
        let unread = store::get_folder_unread(conn, account_id, folder)?;
        counts.add(account_id, folder, unread);
    }
    result["change"] = json!({
        "thread_id": thread_id,
        "account_id": account_id,
        "source_folder": source_folder,
        "source_role": store::folder_role(conn, account_id, source_folder)?,
        "target_folder": target_folder,
        "target_role": target_folder.map(|folder| store::folder_role(conn, account_id, folder)).transpose()?,
        "unread": unread,
        "starred": starred,
        "removed": removed,
    });
    counts.write(&mut result);
    Ok(result)
}

/// Add the unread counts of further mailboxes a mutation touched — a
/// whole-thread flag change reaches every folder the thread spans — to a
/// [`mutation_result`], so clients refresh those badges too.
pub fn add_folder_unreads(
    result: &mut Value,
    conn: &Connection,
    account_id: &str,
    folders: impl IntoIterator<Item = impl AsRef<str>>,
) -> anyhow::Result<()> {
    let mut counts = UnreadCounts::of(result);
    for folder in folders {
        let folder = folder.as_ref();
        if !counts.has(account_id, folder) {
            counts.add(
                account_id,
                folder,
                store::get_folder_unread(conn, account_id, folder)?,
            );
        }
    }
    counts.write(result);
    Ok(())
}

fn encode_starred_cursor(date: i64, id: &str) -> String {
    let value = json!({ "date": date, "id": id });
    format!(
        "starred:{}",
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(&value).unwrap_or_default())
    )
}

fn decode_starred_cursor(cursor: &str) -> Option<(i64, String)> {
    let bytes = URL_SAFE_NO_PAD
        .decode(cursor.strip_prefix("starred:")?.as_bytes())
        .ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    Some((
        value.get("date")?.as_i64()?,
        value.get("id")?.as_str()?.to_string(),
    ))
}

#[cfg(test)]
mod tests;
