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
mod tests {
    use super::*;
    use std::slice;

    #[test]
    fn allocated_message_ids_use_account_domain_and_lifecycle_prefix() {
        let draft = allocate_message_id("me@example.com", true);
        let outgoing = allocate_message_id("me@example.com", false);
        assert!(draft.starts_with("meron-draft-"));
        assert!(outgoing.starts_with("meron-"));
        assert!(!outgoing.starts_with("meron-draft-"));
        assert!(draft.ends_with("@example.com"));
        assert!(outgoing.ends_with("@example.com"));
        assert_ne!(draft, outgoing);
    }

    #[test]
    fn thread_cards_carry_a_preview_of_the_cached_newest_body() {
        // The list shows a snippet of each thread's newest mail after its
        // subject (or on a line of its own), read from the cached body; a mail
        // whose body was never fetched has none rather than holding up the page.
        let conn = Connection::open_in_memory().unwrap();
        store::run_migrations(&conn).unwrap();
        store::ensure_folder(&conn, "me@example.com", "INBOX").unwrap();
        let headers = vec![
            MessageHeader {
                uid: 1,
                subject: "Cached".to_string(),
                date: 300,
                thread_key: "cached@example.com".to_string(),
                folder: "INBOX".to_string(),
                ..Default::default()
            },
            MessageHeader {
                uid: 2,
                subject: "Not fetched".to_string(),
                date: 200,
                thread_key: "fresh@example.com".to_string(),
                folder: "INBOX".to_string(),
                ..Default::default()
            },
        ];
        store::upsert_messages(&conn, "me@example.com", "INBOX", &headers).unwrap();
        store::save_cached_message(
            &conn,
            "me@example.com",
            "INBOX",
            1,
            &crate::parse::Message {
                subject: "Cached".to_string(),
                body: "Hi team,\n\n  the build is green again.".to_string(),
                ..Default::default()
            },
        )
        .unwrap();

        let cards =
            thread_cards_json(&conn, "me@example.com", "INBOX", headers, &HashSet::new()).unwrap();
        let preview_of = |subject: &str| {
            cards
                .iter()
                .find(|card| card["subject"] == subject)
                .map(|card| card["preview"].as_str().unwrap().to_string())
                .unwrap()
        };
        assert_eq!(preview_of("Cached"), "Hi team, the build is green again.");
        assert_eq!(preview_of("Not fetched"), "");
    }

    #[test]
    fn starred_cards_stop_at_the_budget_even_within_one_root_thread() {
        // Expanding a starred hit re-reads its whole root thread, so a root that
        // branched by subject hands back branches the budget never admitted.
        // Those must not ride along: the budget is what bounds both the work
        // here and the list the caller then pages through.
        let conn = Connection::open_in_memory().unwrap();
        store::run_migrations(&conn).unwrap();
        store::ensure_folder(&conn, "me@example.com", "INBOX").unwrap();
        store::upsert_messages(
            &conn,
            "me@example.com",
            "INBOX",
            &[
                MessageHeader {
                    uid: 1,
                    subject: "Sprint planning".to_string(),
                    date: 300,
                    starred: true,
                    thread_key: "root@example.com".to_string(),
                    ..Default::default()
                },
                MessageHeader {
                    uid: 2,
                    subject: "Lunch orders".to_string(),
                    date: 200,
                    starred: true,
                    thread_key: "root@example.com".to_string(),
                    ..Default::default()
                },
            ],
        )
        .unwrap();

        let one = starred_thread_cards(&conn, 1).unwrap();
        assert_eq!(one.len(), 1, "{one:?}");
        // The newest starred branch is the one kept. Card titles carry the root
        // thread's subject, the same for every branch, so the date names which
        // branch this is.
        assert_eq!(one[0].date, 300);

        let both = starred_thread_cards(&conn, 2).unwrap();
        assert_eq!(both.len(), 2, "{both:?}");
    }

    // The list shows a lock on a card whose newest message was encrypted, and
    // none on plain mail.
    #[test]
    fn an_encrypted_card_carries_its_lock() {
        let conn = Connection::open_in_memory().unwrap();
        store::run_migrations(&conn).unwrap();
        store::ensure_folder(&conn, "me@example.com", "INBOX").unwrap();
        let message = |uid: u32, key: &str| MessageHeader {
            uid,
            subject: format!("Note {uid}"),
            date: 100 + uid as i64,
            thread_key: key.to_string(),
            message_id: format!("{uid}@example.com"),
            ..Default::default()
        };
        store::upsert_messages(
            &conn,
            "me@example.com",
            "INBOX",
            &[
                message(1, "mid:1@example.com"),
                message(2, "mid:2@example.com"),
            ],
        )
        .unwrap();
        conn.execute(
            "UPDATE messages SET json = json_set(json, '$.crypto', json('{\"encrypted\":true}')) WHERE uid = 1",
            [],
        )
        .unwrap();

        let (page, _) = store::get_recent_page(
            &conn,
            "me@example.com",
            "INBOX",
            50,
            None,
            store::RecentFilter::default(),
        )
        .unwrap();
        let cards =
            thread_cards_json(&conn, "me@example.com", "INBOX", page, &HashSet::new()).unwrap();
        let lock = |subject: &str| {
            cards
                .iter()
                .find(|card| card["subject"] == subject)
                .unwrap()["encrypted"]
                .clone()
        };
        assert_eq!(lock("Note 1"), "unconfirmed", "{cards:?}");
        assert_eq!(lock("Note 2"), Value::Null);
    }

    // A sender can deliver one message twice to the same folder (GitHub sends a
    // notification once per reason). The reader shows it once, so the card read
    // off the folder's page must count it once too, not floor the cached tally
    #[test]
    fn unread_counts_merge_into_an_action_result_once_per_folder() {
        let mut result = json!({ "ok": true, "moved": 2 });
        let mut counts = UnreadCounts::of(&result);
        counts.add("a", "INBOX", 3);
        counts.add("a", "Archive", 0);
        counts.write(&mut result);

        let mut more = UnreadCounts::default();
        more.add("a", "INBOX", 2);
        more.add("b", "INBOX", 1);
        let mut counts = UnreadCounts::of(&result);
        counts.absorb(more);
        counts.write(&mut result);

        assert_eq!(result["moved"], 2);
        assert_eq!(
            result["folder_unreads"],
            json!({ "a": { "INBOX": 2, "Archive": 0 }, "b": { "INBOX": 1 } })
        );
        assert_eq!(
            result["folder_counts"],
            json!([
                { "account_id": "a", "folder_id": "Archive", "unread": 0 },
                { "account_id": "a", "folder_id": "INBOX", "unread": 2 },
                { "account_id": "b", "folder_id": "INBOX", "unread": 1 },
            ])
        );
    }

    // with an unfolded page.
    #[test]
    fn a_message_delivered_twice_to_one_folder_counts_once_on_its_card() {
        let conn = Connection::open_in_memory().unwrap();
        store::run_migrations(&conn).unwrap();
        store::ensure_folder(&conn, "me@example.com", "INBOX").unwrap();
        let delivery = |uid: u32, date: i64| MessageHeader {
            uid,
            subject: "Issue".to_string(),
            date,
            thread_key: "gmthrid:1".to_string(),
            message_id: "issue@example.com".to_string(),
            ..Default::default()
        };
        store::upsert_messages(
            &conn,
            "me@example.com",
            "INBOX",
            &[delivery(1, 100), delivery(2, 105)],
        )
        .unwrap();

        let (page, _) = store::get_recent_page(
            &conn,
            "me@example.com",
            "INBOX",
            50,
            None,
            store::RecentFilter::default(),
        )
        .unwrap();
        assert_eq!(page.len(), 2);
        let cards =
            thread_cards_json(&conn, "me@example.com", "INBOX", page, &HashSet::new()).unwrap();

        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0]["message_count"], 1);
    }

    // The reader shows a reaction on the message it answers, so the card does
    // not count it; one whose message is not here is a message like any other.
    #[test]
    fn a_reaction_shown_on_its_message_is_not_counted_on_the_card() {
        let conn = Connection::open_in_memory().unwrap();
        store::run_migrations(&conn).unwrap();
        store::ensure_folder(&conn, "me@example.com", "INBOX").unwrap();
        let mail = |uid: u32, id: &str, parent: &str| MessageHeader {
            uid,
            subject: "Lunch".to_string(),
            date: i64::from(uid),
            thread_key: "gmthrid:1".to_string(),
            message_id: id.to_string(),
            in_reply_to: parent.to_string(),
            ..Default::default()
        };
        let headers = vec![
            mail(1, "m1@example.com", ""),
            mail(2, "r1@example.com", "m1@example.com"),
            mail(3, "r2@example.com", "gone@example.com"),
        ];
        store::upsert_messages(&conn, "me@example.com", "INBOX", &headers).unwrap();
        let count = || {
            let cards = thread_cards_json(
                &conn,
                "me@example.com",
                "INBOX",
                headers.clone(),
                &HashSet::new(),
            )
            .unwrap();
            cards[0]["message_count"].clone()
        };
        assert_eq!(count(), 3, "not known to be reactions before their bodies");
        for (uid, id) in [(2, "r1@example.com"), (3, "r2@example.com")] {
            let body = crate::parse::Message {
                message_id: id.to_string(),
                reaction: Some("👍".to_string()),
                ..Default::default()
            };
            store::save_cached_message(&conn, "me@example.com", "INBOX", uid, &body).unwrap();
        }
        assert_eq!(count(), 2);
    }

    // A search page is a slice of the merged mailbox+Sent results. When the
    // thread's copy in the searched mailbox sits below the page — an old hit,
    // pushed down by the reply that was just sent — the page alone would leave
    // the card on Sent, minting a second id for a thread the list already shows
    // under the mailbox's.
    #[test]
    fn a_search_card_keeps_the_searched_mailbox_even_when_its_copy_paged_out() {
        let conn = Connection::open_in_memory().unwrap();
        store::run_migrations(&conn).unwrap();
        store::ensure_folder(&conn, "me@example.com", "INBOX").unwrap();
        store::ensure_folder(&conn, "me@example.com", "Sent").unwrap();
        let inbox_copy = MessageHeader {
            uid: 1,
            folder: "INBOX".to_string(),
            subject: "Topic".to_string(),
            date: 100,
            thread_key: "root@example.com".to_string(),
            ..Default::default()
        };
        let sent_reply = MessageHeader {
            uid: 9,
            folder: "Sent".to_string(),
            subject: "Re: Topic".to_string(),
            date: 300,
            thread_key: "root@example.com".to_string(),
            ..Default::default()
        };
        store::upsert_messages(&conn, "me@example.com", "INBOX", &[inbox_copy]).unwrap();
        store::upsert_messages(&conn, "me@example.com", "Sent", &[sent_reply.clone()]).unwrap();

        // Only the reply made the page.
        let cards = thread_cards_json(
            &conn,
            "me@example.com",
            "INBOX",
            vec![sent_reply],
            &HashSet::new(),
        )
        .unwrap();

        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0]["folder_id"], "INBOX");
        assert_eq!(
            cards[0]["thread_id"],
            format_thread_id("me@example.com", "INBOX", "root@example.com#Topic")
        );
        // Both copies are one thread, page or no page — and the title is the
        // cached Inbox root's, not the reply that was all the page carried.
        assert_eq!(cards[0]["message_count"], 2);
        assert_eq!(cards[0]["subject"], "Topic");
    }

    // A thread several people replied to lists each of them once, oldest first,
    // with the account's own messages as one "me" — not just the newest sender.
    #[test]
    fn a_card_lists_every_distinct_sender_oldest_first() {
        let conn = Connection::open_in_memory().unwrap();
        store::run_migrations(&conn).unwrap();
        store::ensure_folder(&conn, "me@example.com", "INBOX").unwrap();
        store::ensure_folder(&conn, "me@example.com", "Sent").unwrap();
        let header = |uid: u32, date: i64, name: &str, addr: &str| MessageHeader {
            uid,
            folder: "INBOX".to_string(),
            subject: "Topic".to_string(),
            date,
            thread_key: "root@example.com".to_string(),
            from_name: name.to_string(),
            from_addr: addr.to_string(),
            message_id: format!("<{uid}@example.com>"),
            ..Default::default()
        };
        let inbox = vec![
            header(1, 100, "Alice Smith", "alice@example.com"),
            header(3, 300, "", "bob@example.com"),
            header(4, 400, "Alice Smith", "Alice@Example.com"),
        ];
        let mut sent = header(2, 200, "Me", "me@example.com");
        sent.folder = "Sent".to_string();
        store::upsert_messages(&conn, "me@example.com", "INBOX", &inbox).unwrap();
        store::upsert_messages(&conn, "me@example.com", "Sent", &[sent]).unwrap();

        let cards = thread_cards_json(
            &conn,
            "me@example.com",
            "INBOX",
            vec![inbox[2].clone()],
            &HashSet::new(),
        )
        .unwrap();

        assert_eq!(cards.len(), 1);
        assert_eq!(
            cards[0]["senders"],
            json!([
                { "name": "Alice", "me": false },
                { "name": "", "me": true },
                { "name": "bob", "me": false },
            ])
        );
        assert_eq!(cards[0]["senders_truncated"], false);

        // Two more voices: the opener stays, the middle collapses into the gap.
        let more = vec![
            header(5, 500, "Carol King", "carol@example.com"),
            header(6, 600, "Dave", "dave@example.com"),
        ];
        store::upsert_messages(&conn, "me@example.com", "INBOX", &more).unwrap();
        let cards = thread_cards_json(
            &conn,
            "me@example.com",
            "INBOX",
            vec![more[1].clone()],
            &HashSet::new(),
        )
        .unwrap();
        assert_eq!(
            cards[0]["senders"],
            json!([
                { "name": "Alice", "me": false },
                { "name": "Carol", "me": false },
                { "name": "Dave", "me": false },
            ])
        );
        assert_eq!(cards[0]["senders_truncated"], true);

        // Bob, an early voice, sends the latest reply: he is one of the two most
        // recent, not elided for having joined before Carol.
        let bob_again = header(7, 700, "", "bob@example.com");
        store::upsert_messages(&conn, "me@example.com", "INBOX", &[bob_again.clone()]).unwrap();
        let cards = thread_cards_json(
            &conn,
            "me@example.com",
            "INBOX",
            vec![bob_again],
            &HashSet::new(),
        )
        .unwrap();
        assert_eq!(
            cards[0]["senders"],
            json!([
                { "name": "Alice", "me": false },
                { "name": "Dave", "me": false },
                { "name": "bob", "me": false },
            ])
        );
        assert_eq!(cards[0]["senders_truncated"], true);
    }

    // Tracker notifications all come from one address, each under the commenter's
    // name. Those are different people, not one sender.
    #[test]
    fn senders_sharing_an_address_are_told_apart_by_name() {
        let conn = Connection::open_in_memory().unwrap();
        store::run_migrations(&conn).unwrap();
        store::ensure_folder(&conn, "me@example.com", "INBOX").unwrap();
        let header = |uid: u32, name: &str| MessageHeader {
            uid,
            folder: "INBOX".to_string(),
            subject: "Re: [org/repo] Issue".to_string(),
            date: i64::from(uid) * 100,
            thread_key: "issue@tracker.example".to_string(),
            from_name: name.to_string(),
            from_addr: "notifications@tracker.example".to_string(),
            message_id: format!("<{uid}@tracker.example>"),
            ..Default::default()
        };
        let inbox = vec![
            header(1, "Carol Diaz"),
            header(2, "devuser42"),
            header(3, "Dana Evans"),
        ];
        store::upsert_messages(&conn, "me@example.com", "INBOX", &inbox).unwrap();

        let cards = thread_cards_json(
            &conn,
            "me@example.com",
            "INBOX",
            vec![inbox[2].clone()],
            &HashSet::new(),
        )
        .unwrap();

        assert_eq!(
            cards[0]["senders"],
            json!([
                { "name": "Carol", "me": false },
                { "name": "devuser42", "me": false },
                { "name": "Dana", "me": false },
            ])
        );
    }

    // One person writing once with a display name and once without is still one
    // sender — but on a shared notification address, a nameless message cannot
    // be credited to any one of several named participants.
    #[test]
    fn a_nameless_message_joins_its_address_only_when_one_name_is_known() {
        let conn = Connection::open_in_memory().unwrap();
        store::run_migrations(&conn).unwrap();
        store::ensure_folder(&conn, "me@example.com", "INBOX").unwrap();
        // Each thread's key doubles as its subject, to find its card by.
        let header = |uid: u32, key: &str, name: &str, addr: &str| MessageHeader {
            uid,
            folder: "INBOX".to_string(),
            subject: key.to_string(),
            date: i64::from(uid) * 100,
            thread_key: key.to_string(),
            from_name: name.to_string(),
            from_addr: addr.to_string(),
            message_id: format!("<{uid}@example.com>"),
            ..Default::default()
        };
        let messages = vec![
            // Alice's nameless message comes first; the card still says "Alice".
            header(1, "a@example.com", "", "alice@example.com"),
            header(2, "a@example.com", "Bob", "bob@example.com"),
            header(3, "a@example.com", "Alice Smith", "alice@example.com"),
            header(
                4,
                "gh@example.com",
                "Carol Diaz",
                "notifications@tracker.example",
            ),
            header(5, "gh@example.com", "", "notifications@tracker.example"),
            header(
                6,
                "gh@example.com",
                "devuser42",
                "notifications@tracker.example",
            ),
        ];
        store::upsert_messages(&conn, "me@example.com", "INBOX", &messages).unwrap();

        let cards = thread_cards_json(
            &conn,
            "me@example.com",
            "INBOX",
            vec![messages[2].clone(), messages[5].clone()],
            &HashSet::new(),
        )
        .unwrap();

        let senders = |subject: &str| {
            cards
                .iter()
                .find(|card| card["subject"] == subject)
                .unwrap()["senders"]
                .clone()
        };
        assert_eq!(
            senders("a@example.com"),
            json!([{ "name": "Alice", "me": false }, { "name": "Bob", "me": false }])
        );
        assert_eq!(
            senders("gh@example.com"),
            json!([
                { "name": "Carol", "me": false },
                { "name": "notifications", "me": false },
                { "name": "devuser42", "me": false },
            ])
        );
    }

    // A `uid:` key names a message by (folder, uid) — the fallback for one with
    // no threading headers — so a page that spans folders can carry two
    // unrelated cards under `uid:7`. Neither may answer for the other.
    #[test]
    fn same_uid_cards_in_two_folders_keep_their_own_titles_and_counts() {
        let conn = Connection::open_in_memory().unwrap();
        store::run_migrations(&conn).unwrap();
        store::ensure_folder(&conn, "me@example.com", "INBOX").unwrap();
        store::ensure_folder(&conn, "me@example.com", "Sent").unwrap();
        let inbox = MessageHeader {
            uid: 7,
            folder: "INBOX".to_string(),
            subject: "Inbox topic".to_string(),
            date: 100,
            ..Default::default()
        };
        let sent = MessageHeader {
            uid: 7,
            folder: "Sent".to_string(),
            subject: "Sent topic".to_string(),
            date: 300,
            ..Default::default()
        };
        store::upsert_messages(&conn, "me@example.com", "INBOX", slice::from_ref(&inbox)).unwrap();
        store::upsert_messages(&conn, "me@example.com", "Sent", slice::from_ref(&sent)).unwrap();

        let cards = thread_cards_json(
            &conn,
            "me@example.com",
            "INBOX",
            vec![sent, inbox],
            &HashSet::new(),
        )
        .unwrap();

        assert_eq!(cards.len(), 2, "{cards:?}");
        let title = |folder: &str| {
            cards
                .iter()
                .find(|card| card["folder_id"] == folder)
                .unwrap_or_else(|| panic!("no card in {folder}: {cards:?}"))["subject"]
                .clone()
        };
        assert_eq!(title("INBOX"), "Inbox topic");
        assert_eq!(title("Sent"), "Sent topic");
    }

    #[test]
    fn folder_delete_gate_requires_a_synced_ordinary_folder() {
        let conn = Connection::open_in_memory().unwrap();
        store::run_migrations(&conn).unwrap();
        store::upsert_folders(
            &conn,
            "me@example.com",
            &[
                crate::imap::Folder {
                    name: "Projects".to_string(),
                    delimiter: Some("/".to_string()),
                    ..Default::default()
                },
                crate::imap::Folder {
                    name: "Projects/2026".to_string(),
                    delimiter: Some("/".to_string()),
                    ..Default::default()
                },
                crate::imap::Folder {
                    name: "Projects/2026/Q1".to_string(),
                    delimiter: Some("/".to_string()),
                    ..Default::default()
                },
                crate::imap::Folder {
                    name: "Localized Sent".to_string(),
                    delimiter: Some("/".to_string()),
                    special_use: Some("sent".to_string()),
                    ..Default::default()
                },
                crate::imap::Folder {
                    name: "Mail".to_string(),
                    delimiter: Some("/".to_string()),
                    ..Default::default()
                },
                crate::imap::Folder {
                    name: "Mail/Archive".to_string(),
                    delimiter: Some("/".to_string()),
                    special_use: Some("archive".to_string()),
                    ..Default::default()
                },
            ],
        )
        .unwrap();

        // A parent goes with its subfolders, so nesting is no bar on its own.
        assert!(check_folder_deletable(&conn, "me@example.com", "Projects").is_ok());
        assert!(
            check_folder_deletable(&conn, "me@example.com", "Localized Sent")
                .unwrap_err()
                .contains("special folder")
        );
        // ...but a special-use folder buried in the subtree still blocks it.
        assert!(
            check_folder_deletable(&conn, "me@example.com", "Mail")
                .unwrap_err()
                .contains("Mail/Archive is a special folder")
        );
        assert!(
            check_folder_deletable(&conn, "me@example.com", "Uncached")
                .unwrap_err()
                .contains("synchronized folder list")
        );
    }

    #[test]
    fn folder_delete_targets_list_the_subtree_deepest_first() {
        let conn = Connection::open_in_memory().unwrap();
        store::run_migrations(&conn).unwrap();
        store::upsert_folders(
            &conn,
            "me@example.com",
            &[
                crate::imap::Folder {
                    name: "Projects".to_string(),
                    delimiter: Some("/".to_string()),
                    ..Default::default()
                },
                crate::imap::Folder {
                    name: "Projects/2026".to_string(),
                    delimiter: Some("/".to_string()),
                    ..Default::default()
                },
                crate::imap::Folder {
                    name: "Projects/2026/Q1".to_string(),
                    delimiter: Some("/".to_string()),
                    ..Default::default()
                },
                crate::imap::Folder {
                    name: "Projects2".to_string(),
                    delimiter: Some("/".to_string()),
                    ..Default::default()
                },
                crate::imap::Folder {
                    name: "Flat".to_string(),
                    delimiter: None,
                    ..Default::default()
                },
                crate::imap::Folder {
                    name: "Flat/Independent".to_string(),
                    delimiter: None,
                    ..Default::default()
                },
            ],
        )
        .unwrap();

        // Every child comes before its own parent, and the lookalike sibling
        // that merely shares a name prefix stays out of it.
        assert_eq!(
            folder_delete_targets(&conn, "me@example.com", "Projects").unwrap(),
            vec![
                "Projects/2026/Q1".to_string(),
                "Projects/2026".to_string(),
                "Projects".to_string(),
            ]
        );
        assert_eq!(
            folder_delete_targets(&conn, "me@example.com", "Projects/2026/Q1").unwrap(),
            vec!["Projects/2026/Q1".to_string()]
        );
        // A NIL hierarchy delimiter makes slash ordinary name punctuation.
        assert_eq!(
            folder_delete_targets(&conn, "me@example.com", "Flat").unwrap(),
            vec!["Flat".to_string()]
        );
    }

    fn starred_card(value: Value) -> StarredItem {
        StarredItem::Mail(serde_json::from_value(value).unwrap())
    }

    #[test]
    fn starred_page_filters_and_pages_with_an_opaque_cursor() {
        let items = || {
            vec![
                starred_card(json!({"id":"three","date":300,"subject":"Other"})),
                StarredItem::Feed(Box::new(crate::thread_read::ThreadMessage {
                    id: "two".into(),
                    date: 200,
                    subject: "Design review".into(),
                    body_html: "<p>review</p>".into(),
                    ..Default::default()
                })),
                starred_card(json!({"id":"one","date":100,"subject":"Design notes"})),
            ]
        };
        let first = json!(starred_page(items(), "design", "all", false, 1, None));
        assert_eq!(first["items"][0]["id"], "two");
        assert_eq!(first["items"][0]["body_html"], "<p>review</p>");
        let cursor = first["next_cursor"].as_str().unwrap();
        assert!(cursor.starts_with("starred:"));
        let second = json!(starred_page(
            items(),
            "design",
            "all",
            false,
            1,
            Some(cursor)
        ));
        assert_eq!(second["items"][0]["id"], "one");
        assert!(second.get("next_cursor").is_none());
    }

    #[test]
    fn starred_page_filters_unread_before_paging() {
        let items = || {
            vec![
                starred_card(json!({"id":"read","date":300,"unread":false})),
                starred_card(json!({"id":"unread-two","date":200,"unread":true})),
                starred_card(json!({"id":"unread-one","date":100,"unread":true})),
            ]
        };
        let first = json!(starred_page(items(), "", "unread", false, 1, None));
        assert_eq!(first["items"][0]["id"], "unread-two");
        let cursor = first["next_cursor"].as_str().unwrap();
        let second = json!(starred_page(items(), "", "unread", false, 1, Some(cursor)));
        assert_eq!(second["items"][0]["id"], "unread-one");
        assert!(second.get("next_cursor").is_none());
    }

    #[test]
    fn starred_page_combines_unread_with_attachments() {
        let items = || {
            vec![
                starred_card(
                    json!({"id":"plain","date":300,"unread":true,"has_attachments":false}),
                ),
                starred_card(json!({"id":"files","date":200,"unread":true,"has_attachments":true})),
                starred_card(
                    json!({"id":"read-files","date":100,"unread":false,"has_attachments":true}),
                ),
            ]
        };
        let page = json!(starred_page(items(), "", "unread", true, 10, None));
        let ids: Vec<&str> = page["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item["id"].as_str())
            .collect();
        assert_eq!(ids, vec!["files"]);
    }

    #[test]
    fn mutation_result_reports_authoritative_counts_and_folder_roles() {
        let conn = Connection::open_in_memory().unwrap();
        store::run_migrations(&conn).unwrap();
        store::ensure_folder(&conn, "me@example.com", "INBOX").unwrap();
        store::ensure_folder(&conn, "me@example.com", "Archive").unwrap();
        conn.execute(
            "INSERT INTO messages(account, folder, msg_id, uid, subject, date, seen)
             VALUES('me@example.com', 'INBOX', 'one', 1, 'One', 2, 0),
                   ('me@example.com', 'Archive', 'two', 2, 'Two', 1, 0)",
            [],
        )
        .unwrap();

        let result = mutation_result(
            json!({ "ok": true }),
            &conn,
            "me@example.com",
            "me@example.com#INBOX#thread",
            "INBOX",
            Some("Archive"),
            Some(false),
            None,
            true,
        )
        .unwrap();

        assert_eq!(result["folder_unreads"]["me@example.com"]["INBOX"], 1);
        assert_eq!(result["folder_unreads"]["me@example.com"]["Archive"], 1);
        assert_eq!(result["change"]["source_role"], "inbox");
        assert_eq!(result["change"]["target_role"], "archive");
        assert_eq!(result["change"]["removed"], true);
        assert_eq!(result["folder_counts"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn thread_id_in_folder_keeps_a_branched_key() {
        let branch = store::branch_compound_key("<root@example.com>", "status");
        let id = format_thread_id("acc", "INBOX", &branch);
        assert_eq!(
            thread_id_in_folder(&id, "Archive"),
            Some(format_thread_id("acc", "Archive", &branch))
        );
        assert_eq!(
            thread_id_in_folder("acc#Archive#7", "inbox"),
            Some("acc#INBOX#7".to_string())
        );
        assert_eq!(thread_id_in_folder("no-folder", "Archive"), None);
    }

    #[test]
    fn archive_plan_moves_a_thread_out_of_its_folder() {
        assert_eq!(
            archive_plan("inbox", "<root@example.com>", "[Gmail]/All Mail"),
            ArchivePlan::Move {
                source_folder: "INBOX".into(),
                in_place: false,
            }
        );
        // A label merely named like the Archive folder is not it.
        assert_eq!(
            archive_plan("Archive", "uid:7", "[Gmail]/All Mail"),
            ArchivePlan::Move {
                source_folder: "Archive".into(),
                in_place: false,
            }
        );
    }

    #[test]
    fn archive_plan_in_the_archive_folder_takes_the_inbox_copies() {
        for archive in ["[Gmail]/All Mail", "Archive"] {
            assert_eq!(
                archive_plan(archive, "<root@example.com>", archive),
                ArchivePlan::Move {
                    source_folder: "INBOX".into(),
                    in_place: true,
                }
            );
        }
    }

    #[test]
    fn archive_plan_never_reads_an_archive_uid_in_the_inbox() {
        assert_eq!(
            archive_plan("[Gmail]/All Mail", "", "[Gmail]/All Mail"),
            ArchivePlan::AlreadyArchived
        );
        assert_eq!(
            archive_plan("[Gmail]/All Mail", "uid:7", "[Gmail]/All Mail"),
            ArchivePlan::AlreadyArchived
        );
    }

    #[test]
    fn archive_result_reports_an_empty_archive_in_place_as_already_archived() {
        let id = "acc#Archive#t.MQ";
        let moved = archive_result(json!({ "ok": true, "moved": 2 }), "Archive", id, true);
        assert_eq!(moved["already_archived"], Value::Null);
        assert_eq!(moved["folder"], "Archive");
        assert_eq!(moved["thread_id"], id);
        let none = archive_result(json!({ "ok": true, "moved": 0 }), "Archive", id, true);
        assert_eq!(none["already_archived"], true);
        // Leaving the Inbox with nothing moved is not "already archived".
        let elsewhere = archive_result(json!({ "ok": true, "moved": 0 }), "Archive", id, false);
        assert_eq!(elsewhere["already_archived"], Value::Null);
        assert_eq!(
            already_archived_result("Archive", id)["already_archived"],
            true
        );
    }
}
