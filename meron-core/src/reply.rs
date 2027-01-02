//! Who a reply addresses and who it merely copies. Desktop and mobile both used
//! to decide this for themselves, in their own language, and drifted: one kept
//! display names in the To line, the other reduced it to a bare address, and a
//! follow-up to our own message addressed us on one platform but not the other.
//! The rule lives here instead, beside the addresses it has to exclude, and
//! travels with every message the core serves (see
//! [`crate::thread_read::thread_message_json`]) so no frontend recomputes it.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

/// The recipients of one reply, as address-list strings with display names
/// intact — exactly what a composer's To and Cc fields hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyRecipients {
    pub to: String,
    pub cc: String,
}

/// The address headers of the message being replied to.
pub struct ReplyTarget<'a> {
    pub from_name: &'a str,
    pub from_addr: &'a str,
    pub reply_to: &'a str,
    pub to: &'a str,
    pub cc: &'a str,
    /// Whether the message sits in the replying account's Sent mailbox (see
    /// [`crate::store::in_sent_mailbox`]), which makes it ours whoever it
    /// claims to be from. Elsewhere its sender decides (see
    /// [`reply_recipients`]).
    pub in_sent: bool,
    /// Whether the message carries delivery headers (see
    /// [`crate::parse::Message::delivered`]): `Some(false)` for a copy written
    /// here and never delivered, `None` while its body isn't cached.
    pub delivered: Option<bool>,
}

/// The user's own addresses, as a reply sees them.
pub struct OwnAddrs<'a> {
    /// The replying account's addresses (primary and send-as aliases): the
    /// reply never addresses these.
    pub account: &'a HashSet<String>,
    /// Every configured account's addresses: a reply copies none of them, and a
    /// follow-up to our own message addresses none of them either.
    pub all: &'a HashSet<String>,
    /// The addresses of every *other* configured account, aliases included. A
    /// send-as alias can be another account's address too (a Gmail account
    /// sending as a forwarding account), and the local account takes on every
    /// account's addresses; mail from such an address is that account's, not
    /// the replying one's.
    pub others: &'a HashSet<String>,
}

/// Build the To and Cc of a reply.
///
/// To is the target's Reply-To, or its From when that header is absent. Nobody
/// is copied unless `reply_all` asks for it: a plain reply may be meant for the
/// sender alone. Our own addresses stay out of both: a reply that copies us
/// back is noise. The sender of incoming mail stays addressed even when it is
/// another of the user's accounts, though: replying to mail one account sent
/// another must reach that account.
///
/// When the replying account sent the target — replying inside a Sent thread,
/// where every message is ours — the reply is a follow-up instead, addressed to
/// the people the original went to rather than back to ourselves. One that went
/// to others only by Cc is followed up with them.
///
/// `reply_all` keeps the other original recipients, everyone in the message's
/// To and Cc alongside us, whom a plain reply drops. They are copied, not
/// addressed, as Gmail and the rest do: the reply is still addressed to the
/// sender alone.
pub fn reply_recipients(target: &ReplyTarget, own: &OwnAddrs, reply_all: bool) -> ReplyRecipients {
    // Outside Sent, a message is ours when it comes from one of the replying
    // account's addresses, delivered copies included: answering our own list
    // post, or a message we copied ourselves on, means following up with its
    // recipients, not writing to ourselves. An address another configured
    // account has too marks only a copy that was never delivered (our sent
    // mail filed in Local Folders, which take on every address): delivered
    // mail from another of the user's accounts is answered to that account,
    // even when this account can send as it too.
    let from = bare_addr(target.from_addr);
    let own_target = target.in_sent
        || (own.account.contains(&from)
            && (!own.others.contains(&from) || target.delivered == Some(false)));
    let ours = own.all;
    // Who the reply may not address: for a follow-up, every address of ours;
    // for incoming mail, only the replying account's own, and not one another
    // configured account has too, which addresses that account as its From
    // would.
    let excluded = |addr: &str| {
        if own_target {
            own.all.contains(addr)
        } else {
            own.account.contains(addr) && !own.others.contains(addr)
        }
    };
    let addressed: Vec<String> = if own_target {
        split_address_list(target.to)
    } else {
        let reply_to = split_address_list(target.reply_to);
        if reply_to.is_empty() {
            vec![from_entry(target)]
        } else {
            reply_to
        }
    };

    let mut to_list = Vec::new();
    let mut to_addrs = HashSet::new();
    for entry in &addressed {
        let addr = bare_addr(entry);
        if addr.is_empty() || excluded(&addr) || !to_addrs.insert(addr) {
            continue;
        }
        to_list.push(entry.clone());
    }
    // Everyone the reply would address is us — a note to self, or a Sent message
    // whose only recipient was another of our own addresses. Reply to it anyway
    // rather than handing the composer an empty To line.
    let only_us = to_list.is_empty();
    if only_us {
        for entry in &addressed {
            let addr = bare_addr(entry);
            if addr.is_empty() || !to_addrs.insert(addr) {
                continue;
            }
            to_list.push(entry.clone());
        }
    }

    let mut copied = Vec::new();
    if reply_all && !own_target {
        copied.extend(split_address_list(target.to));
    }
    // A message of ours with nobody else in its To went to the people in its Cc.
    if reply_all || (own_target && only_us) {
        copied.extend(split_address_list(target.cc));
    }
    let mut cc_list = Vec::new();
    let mut cc_addrs = HashSet::new();
    for entry in copied {
        let addr = bare_addr(&entry);
        if addr.is_empty()
            || ours.contains(&addr)
            || to_addrs.contains(&addr)
            || !cc_addrs.insert(addr)
        {
            continue;
        }
        cc_list.push(entry);
    }

    ReplyRecipients {
        to: to_list.join(", "),
        cc: cc_list.join(", "),
    }
}

/// Whether replying to all would reach anyone a plain reply does not. False
/// makes the two actions identical, and the menus hide reply-all rather than
/// offering a second way to do the same thing.
pub fn reply_all_adds_recipients(target: &ReplyTarget, own: &OwnAddrs) -> bool {
    adds_recipients(
        &reply_recipients(target, own, false),
        &reply_recipients(target, own, true),
    )
}

/// Both reply forms of one message, as the frontends receive them: `to`/`cc`
/// for a plain reply, `all_to`/`all_cc` for reply-all, whether reply-all is
/// worth offering at all, and whether the message takes replies at all (see
/// [`accepts_replies`]). Its TypeScript and Kotlin twins are generated from
/// this struct (scripts/protocol/generate.ts).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct MessageReply {
    pub to: String,
    pub cc: String,
    pub all_to: String,
    pub all_cc: String,
    /// Whether reply-all reaches anyone the plain reply does not; false hides
    /// the reply-all actions.
    pub all_adds_recipients: bool,
    /// False when the reply would go only to a no-reply or bounce address;
    /// quick replies then answer an earlier message.
    pub accepts_replies: bool,
}

impl Default for MessageReply {
    /// What a frontend assumes of a reply the core sent no word on: nobody to
    /// address yet, but nothing that refuses replies either.
    fn default() -> Self {
        MessageReply {
            to: String::new(),
            cc: String::new(),
            all_to: String::new(),
            all_cc: String::new(),
            all_adds_recipients: false,
            accepts_replies: true,
        }
    }
}

/// Both reply forms of one message, decided from its headers.
pub fn message_reply(target: &ReplyTarget, own: &OwnAddrs) -> MessageReply {
    let reply = reply_recipients(target, own, false);
    let all = reply_recipients(target, own, true);
    MessageReply {
        all_adds_recipients: adds_recipients(&reply, &all),
        accepts_replies: accepts_replies(&reply),
        to: reply.to,
        cc: reply.cc,
        all_to: all.to,
        all_cc: all.cc,
    }
}

/// Whether a plain reply reaches anyone who reads it. False when every address
/// it goes to or copies is a no-reply mailbox (GitHub's push notifications set Reply-To
/// noreply@github.com, while the thread's other notifications reply to the
/// pull request) or a bounce sender. Quick replies answer the newest message
/// that accepts replies, rather than one whose reply would bounce.
pub fn accepts_replies(reply: &ReplyRecipients) -> bool {
    let addresses: Vec<String> = addresses_of(reply).collect();
    addresses.is_empty() || addresses.iter().any(|addr| !unattended_address(addr))
}

/// A mailbox nobody reads replies to: no-reply senders (`noreply`, `no-reply`,
/// `do_not_reply`, `accounts-noreply`, ...) and the senders of delivery reports.
pub(crate) fn unattended_address(addr: &str) -> bool {
    let local = addr.rsplit_once('@').map_or(addr, |(local, _)| local);
    // Plus-addressing tags a mailbox without changing whose it is.
    let local = local.split('+').next().unwrap_or(local);
    let normalized: String = local
        .chars()
        .filter(|ch| !matches!(ch, '-' | '_' | '.'))
        .collect::<String>()
        .to_lowercase();
    normalized.contains("noreply")
        || normalized.contains("donotreply")
        || normalized == "mailerdaemon"
        || normalized == "postmaster"
}

fn adds_recipients(reply: &ReplyRecipients, all: &ReplyRecipients) -> bool {
    let existing: HashSet<String> = addresses_of(reply).collect();
    addresses_of(all).any(|addr| !existing.contains(&addr))
}

fn addresses_of(recipients: &ReplyRecipients) -> impl Iterator<Item = String> + '_ {
    split_address_list(&recipients.to)
        .into_iter()
        .chain(split_address_list(&recipients.cc))
        .map(|entry| bare_addr(&entry))
}

fn from_entry(target: &ReplyTarget) -> String {
    let name = target.from_name.trim();
    let addr = target.from_addr.trim();
    if name.is_empty() {
        addr.to_string()
    } else {
        format!("{} <{addr}>", display_name_entry(name))
    }
}

/// A display name as it may appear in an address list. `from_name` is the
/// decoded header text, so a name holding one of RFC 5322's specials — most
/// often `Doe, Jane` — has to be quoted before it goes back into a list, or the
/// comma splits it into a recipient named `Doe` that no address validation
/// accepts.
pub(crate) fn display_name_entry(name: &str) -> String {
    if !name.contains(|c: char| "()<>[]:;@\\,.\"".contains(c) || c.is_control()) {
        return name.to_string();
    }
    let mut quoted = String::with_capacity(name.len() + 2);
    quoted.push('"');
    for ch in name.chars() {
        // A folded or tab-separated name keeps its word break.
        if ch.is_control() {
            if ch.is_whitespace() {
                quoted.push(' ');
            }
            continue;
        }
        if ch == '"' || ch == '\\' {
            quoted.push('\\');
        }
        quoted.push(ch);
    }
    quoted.push('"');
    quoted
}

/// Split a `Name <addr>, addr2` list into its entries, keeping each one's own
/// text and dropping empties.
///
/// A comma inside a quoted display name (`"Doe, Jane" <jane@x.com>`) or inside
/// angle brackets does not separate entries: splitting there produces fragments
/// that match no address, survive the own-address filtering, and go out as
/// malformed recipients. Only the double quote opens a quoted string (RFC 5322);
/// an apostrophe is an ordinary character in a name like O'Connor, and treating
/// it as a delimiter swallows every recipient after it.
pub fn split_address_list(raw: &str) -> Vec<String> {
    let mut entries = Vec::new();
    let mut quoted = false;
    let mut angle_depth = 0usize;
    let mut start = 0usize;
    let mut chars = raw.char_indices();
    while let Some((index, ch)) = chars.next() {
        if quoted {
            match ch {
                '\\' => {
                    chars.next();
                }
                '"' => quoted = false,
                _ => {}
            }
            continue;
        }
        match ch {
            '"' => quoted = true,
            '<' => angle_depth += 1,
            '>' if angle_depth > 0 => angle_depth -= 1,
            ',' if angle_depth == 0 => {
                push_entry(&mut entries, &raw[start..index]);
                start = index + ch.len_utf8();
            }
            _ => {}
        }
    }
    push_entry(&mut entries, &raw[start..]);
    entries
}

fn push_entry(entries: &mut Vec<String>, slice: &str) {
    let entry = slice.trim();
    if !entry.is_empty() {
        entries.push(entry.to_string());
    }
}

/// The bare address of a `Name <addr>` or `addr` entry, lowercased, for
/// comparing recipients regardless of how they were written.
pub fn bare_addr(entry: &str) -> String {
    let (_, addr) = split_angle_addr(entry);
    addr.to_lowercase()
}

/// A `Name <addr>` entry's raw display name and address; a bare address has
/// no name. A `<` inside a quoted name opens no address: the sender chooses
/// the name, and `"Ada <eve@x.com>" <ada@x.com>` must never reach Eve.
pub(crate) fn split_angle_addr(entry: &str) -> (&str, &str) {
    let entry = entry.trim();
    let angle = |start: usize| {
        let rest = &entry[start + 1..];
        let end = rest.find('>')?;
        Some((entry[..start].trim(), rest[..end].trim()))
    };
    let mut quoted = false;
    let mut chars = entry.char_indices();
    while let Some((at, ch)) = chars.next() {
        match ch {
            '\\' if quoted => {
                chars.next();
            }
            '"' => quoted = !quoted,
            '<' if !quoted => return angle(at).unwrap_or(("", entry)),
            _ => {}
        }
    }
    // A quote never closed is part of a malformed name, not a quoted one.
    if quoted && let Some(found) = entry.rfind('<').and_then(angle) {
        return found;
    }
    ("", entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ours() -> HashSet<String> {
        ["me@example.com", "sales@example.com"]
            .into_iter()
            .map(str::to_string)
            .collect()
    }

    fn own(addrs: &HashSet<String>) -> OwnAddrs<'_> {
        static NONE: std::sync::LazyLock<HashSet<String>> = std::sync::LazyLock::new(HashSet::new);
        OwnAddrs {
            account: addrs,
            all: addrs,
            others: &NONE,
        }
    }

    fn incoming() -> ReplyTarget<'static> {
        ReplyTarget {
            from_name: "Them",
            from_addr: "them@example.com",
            reply_to: "",
            to: "me@example.com, Alice <alice@example.com>",
            cc: "bob@example.com",
            in_sent: false,
            delivered: None,
        }
    }

    #[test]
    fn plain_reply_addresses_the_sender_alone() {
        let reply = reply_recipients(&incoming(), &own(&ours()), false);
        assert_eq!(reply.to, "Them <them@example.com>");
        assert_eq!(reply.cc, "");
    }

    #[test]
    fn a_plain_follow_up_leaves_the_cc_out_unless_nobody_else_is_left() {
        let target = ReplyTarget {
            from_name: "Me",
            from_addr: "me@example.com",
            to: "them@example.com",
            in_sent: true,
            ..incoming()
        };
        let reply = reply_recipients(&target, &own(&ours()), false);
        assert_eq!(reply.to, "them@example.com");
        assert_eq!(reply.cc, "");
        assert!(reply_all_adds_recipients(&target, &own(&ours())));

        let only_copied = ReplyTarget { to: "", ..target };
        let reply = reply_recipients(&only_copied, &own(&ours()), false);
        assert_eq!(reply.to, "");
        assert_eq!(reply.cc, "bob@example.com");
        assert!(!reply_all_adds_recipients(&only_copied, &own(&ours())));
    }

    #[test]
    fn reply_all_copies_the_other_recipients_without_our_own() {
        let reply = reply_recipients(&incoming(), &own(&ours()), true);
        assert_eq!(reply.to, "Them <them@example.com>");
        assert_eq!(reply.cc, "Alice <alice@example.com>, bob@example.com");
    }

    #[test]
    fn reply_to_header_wins_over_from() {
        let target = ReplyTarget {
            reply_to: "List <list@example.com>",
            ..incoming()
        };
        assert_eq!(
            reply_recipients(&target, &own(&ours()), true).to,
            "List <list@example.com>"
        );
    }

    #[test]
    fn a_sender_listed_in_to_is_not_copied_as_well() {
        let target = ReplyTarget {
            from_name: "",
            from_addr: "them@example.com",
            reply_to: "",
            to: "them@example.com, sales@example.com, alice@example.com",
            cc: "",
            in_sent: false,
            delivered: None,
        };
        let reply = reply_recipients(&target, &own(&ours()), true);
        assert_eq!(reply.to, "them@example.com");
        assert_eq!(reply.cc, "alice@example.com");
    }

    #[test]
    fn our_own_message_is_a_follow_up_to_its_recipients() {
        let target = ReplyTarget {
            from_name: "Me",
            from_addr: "me@example.com",
            reply_to: "",
            to: "them@example.com, alice@example.com",
            cc: "bob@example.com",
            in_sent: true,
            delivered: None,
        };
        let reply = reply_recipients(&target, &own(&ours()), true);
        assert_eq!(reply.to, "them@example.com, alice@example.com");
        assert_eq!(reply.cc, "bob@example.com");
    }

    #[test]
    fn a_note_to_self_still_has_a_recipient() {
        let target = ReplyTarget {
            from_name: "Me",
            from_addr: "me@example.com",
            reply_to: "",
            to: "sales@example.com",
            cc: "",
            in_sent: true,
            delivered: None,
        };
        assert_eq!(
            reply_recipients(&target, &own(&ours()), false).to,
            "sales@example.com"
        );
    }

    fn addrs(list: &[&str]) -> HashSet<String> {
        list.iter().map(|addr| addr.to_string()).collect()
    }

    /// Two configured accounts, `me@` replying and `other@` elsewhere: the
    /// replying account's addresses, everyone's, and the other account's.
    fn two_accounts() -> (HashSet<String>, HashSet<String>, HashSet<String>) {
        (
            addrs(&["me@example.com"]),
            addrs(&["me@example.com", "other@example.net"]),
            addrs(&["other@example.net"]),
        )
    }

    #[test]
    fn mail_from_another_of_our_accounts_is_answered_like_any_other() {
        let (account, all, others) = two_accounts();
        let own = OwnAddrs {
            account: &account,
            all: &all,
            others: &others,
        };
        let target = ReplyTarget {
            from_name: "Other",
            from_addr: "other@example.net",
            reply_to: "",
            to: "me@example.com, alice@example.com",
            cc: "",
            in_sent: false,
            delivered: None,
        };
        let reply = reply_recipients(&target, &own, false);
        assert_eq!(reply.to, "Other <other@example.net>");
        assert_eq!(reply.cc, "");
        let all_reply = reply_recipients(&target, &own, true);
        assert_eq!(all_reply.to, "Other <other@example.net>");
        assert_eq!(all_reply.cc, "alice@example.com");

        // An explicit Reply-To naming another of our accounts is kept too, while
        // the replying account itself is still left out.
        let reply_to = ReplyTarget {
            from_name: "",
            from_addr: "them@example.com",
            reply_to: "other@example.net, me@example.com, team@example.com",
            ..target
        };
        assert_eq!(
            reply_recipients(&reply_to, &own, false).to,
            "other@example.net, team@example.com"
        );
    }

    #[test]
    fn a_follow_up_to_our_own_message_skips_our_other_accounts() {
        let (account, all, others) = two_accounts();
        let own = OwnAddrs {
            account: &account,
            all: &all,
            others: &others,
        };
        let target = ReplyTarget {
            from_name: "Me",
            from_addr: "me@example.com",
            reply_to: "",
            to: "other@example.net, alice@example.com",
            cc: "",
            in_sent: true,
            delivered: None,
        };
        assert_eq!(
            reply_recipients(&target, &own, false).to,
            "alice@example.com"
        );
        // Sent only to another of our accounts: still addressed to it.
        let only_ours = ReplyTarget {
            to: "Other <other@example.net>",
            ..target
        };
        assert_eq!(
            reply_recipients(&only_ours, &own, false).to,
            "Other <other@example.net>"
        );
    }

    #[test]
    fn a_received_note_to_self_is_answered_to_ourselves() {
        let target = ReplyTarget {
            from_name: "Me",
            from_addr: "me@example.com",
            reply_to: "",
            to: "me@example.com",
            cc: "",
            in_sent: false,
            delivered: None,
        };
        assert_eq!(
            reply_recipients(&target, &own(&ours()), false).to,
            "me@example.com"
        );
    }

    #[test]
    fn mail_from_an_alias_that_is_another_account_is_answered_to_it() {
        // Account G sends as a@, which is also configured as its own account.
        // A's mail to B, delivered to G, is A's to answer, not a follow-up.
        let account = addrs(&["g@example.com", "a@example.com"]);
        let all = addrs(&["g@example.com", "a@example.com", "b@example.net"]);
        let others = addrs(&["a@example.com", "b@example.net"]);
        let own = OwnAddrs {
            account: &account,
            all: &all,
            others: &others,
        };
        let target = ReplyTarget {
            from_name: "",
            from_addr: "a@example.com",
            reply_to: "",
            to: "b@example.net",
            cc: "",
            in_sent: false,
            delivered: None,
        };
        assert_eq!(reply_recipients(&target, &own, false).to, "a@example.com");
        // Copying someone else changes nothing: it is still A's message.
        let copied = ReplyTarget {
            to: "b@example.net, alice@example.com",
            ..target
        };
        assert_eq!(reply_recipients(&copied, &own, false).to, "a@example.com");
        // So is a Reply-To naming it alongside someone else.
        let reply_to = ReplyTarget {
            from_addr: "them@example.com",
            reply_to: "a@example.com, team@example.com",
            to: "g@example.com",
            ..target
        };
        assert_eq!(
            reply_recipients(&reply_to, &own, false).to,
            "a@example.com, team@example.com"
        );
    }

    #[test]
    fn local_folders_answer_the_sender_of_mail_filed_there() {
        // The local account takes on every account's addresses, so each of
        // them is another account's too.
        let all = addrs(&["a@example.com", "b@example.net"]);
        let own = OwnAddrs {
            account: &all,
            all: &all,
            others: &all,
        };
        let target = ReplyTarget {
            from_name: "B",
            from_addr: "b@example.net",
            reply_to: "",
            to: "a@example.com, alice@example.com",
            cc: "",
            in_sent: false,
            delivered: None,
        };
        assert_eq!(
            reply_recipients(&target, &own, false).to,
            "B <b@example.net>"
        );
    }

    #[test]
    fn our_sent_mail_filed_in_local_folders_is_still_followed_up() {
        let all = addrs(&["a@example.com", "b@example.net"]);
        let own = OwnAddrs {
            account: &all,
            all: &all,
            others: &all,
        };
        let target = ReplyTarget {
            from_name: "A",
            from_addr: "a@example.com",
            reply_to: "",
            to: "alice@example.com",
            cc: "",
            in_sent: false,
            delivered: Some(false),
        };
        assert_eq!(
            reply_recipients(&target, &own, false).to,
            "alice@example.com"
        );
    }

    #[test]
    fn a_self_copied_message_to_our_other_account_follows_up_with_it() {
        let (account, all, others) = two_accounts();
        let own = OwnAddrs {
            account: &account,
            all: &all,
            others: &others,
        };
        let target = ReplyTarget {
            from_name: "Me",
            from_addr: "me@example.com",
            reply_to: "",
            to: "other@example.net",
            cc: "alice@example.com, me@example.com",
            in_sent: false,
            delivered: None,
        };
        let reply = reply_recipients(&target, &own, false);
        assert_eq!(reply.to, "other@example.net");
        assert_eq!(reply.cc, "alice@example.com");
    }

    #[test]
    fn a_delivered_copy_of_our_own_message_follows_up_with_its_recipients() {
        // A list post, or a message we copied ourselves on, comes back with
        // delivery headers: received, but still ours to follow up.
        let target = ReplyTarget {
            from_name: "Me",
            from_addr: "me@example.com",
            reply_to: "",
            to: "List <list@example.org>",
            cc: "me@example.com",
            in_sent: false,
            delivered: None,
        };
        let reply = reply_recipients(&target, &own(&ours()), false);
        assert_eq!(reply.to, "List <list@example.org>");
        assert_eq!(reply.cc, "");
    }

    #[test]
    fn reply_all_is_offered_only_when_it_reaches_someone_new() {
        let only_us = ReplyTarget {
            to: "me@example.com",
            cc: "",
            ..incoming()
        };
        assert!(!reply_all_adds_recipients(&only_us, &own(&ours())));
        // Our own alias alongside us is nobody new.
        let alias = ReplyTarget {
            to: "me@example.com, sales@example.com",
            cc: "",
            ..incoming()
        };
        assert!(!reply_all_adds_recipients(&alias, &own(&ours())));
        // A plain reply drops a third party in Cc.
        let copied = ReplyTarget {
            to: "me@example.com",
            cc: "bob@example.com",
            ..incoming()
        };
        assert!(reply_all_adds_recipients(&copied, &own(&ours())));
        // The sender in Cc, written differently, is still the sender.
        let restated = ReplyTarget {
            to: "me@example.com",
            cc: "Them <THEM@example.com>",
            ..incoming()
        };
        assert!(!reply_all_adds_recipients(&restated, &own(&ours())));
        assert!(reply_all_adds_recipients(&incoming(), &own(&ours())));
    }

    #[test]
    fn a_comma_inside_a_quoted_name_does_not_split_the_entry() {
        assert_eq!(
            split_address_list("\"Doe, Jane\" <jane@x.com>, bob@x.com"),
            vec!["\"Doe, Jane\" <jane@x.com>", "bob@x.com"]
        );
        assert_eq!(split_address_list("O'Connor <pat@x.com>").len(), 1);
        assert_eq!(split_address_list("  ,  ").len(), 0);
    }

    #[test]
    fn a_display_name_with_a_comma_is_quoted_as_one_recipient() {
        let target = ReplyTarget {
            from_name: "Doe, Jane",
            from_addr: "jane@example.com",
            reply_to: "",
            to: "me@example.com",
            cc: "",
            in_sent: false,
            delivered: None,
        };
        let reply = reply_recipients(&target, &own(&ours()), false);
        assert_eq!(reply.to, "\"Doe, Jane\" <jane@example.com>");
        assert_eq!(split_address_list(&reply.to).len(), 1);
        assert_eq!(bare_addr(&reply.to), "jane@example.com");

        let quoting = ReplyTarget {
            from_name: "Jane \"J\" Doe",
            ..target
        };
        assert_eq!(
            reply_recipients(&quoting, &own(&ours()), false).to,
            "\"Jane \\\"J\\\" Doe\" <jane@example.com>"
        );
        assert_eq!(display_name_entry("Doe,\tJane"), "\"Doe, Jane\"");
    }

    fn replying_to(to: &str) -> bool {
        replying_to_and_copying(to, "")
    }

    fn replying_to_and_copying(to: &str, cc: &str) -> bool {
        accepts_replies(&ReplyRecipients {
            to: to.to_string(),
            cc: cc.to_string(),
        })
    }

    #[test]
    fn no_reply_and_bounce_senders_do_not_accept_replies() {
        for unattended in [
            "nonbili/meron <noreply@github.com>",
            "no-reply@example.com",
            "Do_Not_Reply@example.com",
            "donotreply+abc@example.com",
            "accounts-noreply@google.com",
            "MAILER-DAEMON@mx.example.com",
            "postmaster@microsoft.com",
        ] {
            assert!(!replying_to(unattended), "{unattended}");
        }
        for attended in [
            "nonbili/meron <reply+AAIIKG@reply.github.com>",
            "ann@example.com",
            "noreply@github.com, ann@example.com",
            "",
        ] {
            assert!(replying_to(attended), "{attended}");
        }
        // Someone copied still reads it.
        assert!(replying_to_and_copying(
            "noreply@example.com",
            "Alice <alice@example.com>"
        ));
        assert!(!replying_to_and_copying(
            "noreply@example.com",
            "postmaster@example.com"
        ));
        // A plain reply to a no-reply sender who copied Alice reaches only the
        // sender.
        let target = ReplyTarget {
            from_name: "Bot",
            from_addr: "noreply@example.com",
            reply_to: "",
            to: "me@example.com",
            cc: "alice@example.com",
            in_sent: false,
            delivered: None,
        };
        assert!(!message_reply(&target, &own(&ours())).accepts_replies);
    }

    #[test]
    fn the_bridge_field_carries_both_reply_forms() {
        let value = serde_json::to_value(message_reply(&incoming(), &own(&ours()))).unwrap();
        assert_eq!(value["to"], "Them <them@example.com>");
        assert_eq!(value["cc"], "");
        assert_eq!(value["all_to"], "Them <them@example.com>");
        assert_eq!(
            value["all_cc"],
            "Alice <alice@example.com>, bob@example.com"
        );
        assert_eq!(value["all_adds_recipients"], true);
        assert_eq!(value["accepts_replies"], true);
    }
}
