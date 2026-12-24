//! Whom to mention in a chat.

use anyhow::Result;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::adapter::Member;

/// How many to suggest.
pub(super) const SUGGESTED: usize = 8;
/// How long a list of everybody in a chat is good for.
const KEPT: Duration = Duration::from_secs(120);
/// How long to go without one after asking for it failed.
const KEPT_FAILURE: Duration = Duration::from_secs(20);
/// How long to wait for the service: somebody is typing.
pub(super) const PATIENCE: Duration = Duration::from_secs(8);

/// Everybody in the chats asked about not long ago, by account and
/// conversation.
#[derive(Default)]
pub(super) struct Known(HashMap<(String, String), (Instant, Vec<Member>)>);

impl Known {
    pub fn get(&mut self, account: &str, conversation: &str) -> Option<&[Member]> {
        let now = Instant::now();
        self.0.retain(|_, (until, _)| *until > now);
        let key = (account.to_string(), conversation.to_string());
        self.0.get(&key).map(|(_, members)| &**members)
    }

    pub fn put(&mut self, account: &str, conversation: &str, members: Vec<Member>, failed: bool) {
        let kept = if failed { KEPT_FAILURE } else { KEPT };
        let key = (account.to_string(), conversation.to_string());
        self.0.insert(key, (Instant::now() + kept, members));
    }
}

/// Those that `typed` may mean, the likeliest first. `recent` are the ones who
/// wrote last.
pub(super) fn matching(
    members: &[Member],
    recent: &[Member],
    typed: &str,
    me: Option<&str>,
) -> Vec<Member> {
    let typed = typed.trim().to_lowercase();
    let mut found: Vec<(usize, usize, String, &Member)> = members
        .iter()
        .filter(|member| Some(&*member.id) != me && !member.name.trim().is_empty())
        .filter_map(|member| {
            let name = member.name.to_lowercase();
            let handle = member.handle.to_lowercase();
            let handle = handle.trim_start_matches('@');
            let rank = if name.starts_with(&typed) || handle.starts_with(&typed) {
                0
            } else if name.split_whitespace().any(|word| word.starts_with(&typed)) {
                1
            } else if name.contains(&typed) {
                2
            } else {
                return None;
            };
            let last = recent.iter().position(|other| other.id == member.id);
            Some((rank, last.unwrap_or(usize::MAX), name, member))
        })
        .collect();
    found.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    found.dedup_by(|a, b| a.3.id == b.3.id);
    let found = found.into_iter().take(SUGGESTED);
    found.map(|(.., member)| member.clone()).collect()
}

/// Those whose name has `typed` in it, by name, this account first.
pub(super) fn listed(members: Vec<Member>, typed: &str, me: Option<&str>) -> Vec<Member> {
    let typed = typed.to_lowercase();
    let mut found: Vec<Member> = members
        .into_iter()
        .filter(|member| {
            let of = [&member.name, &member.handle];
            of.iter().any(|one| one.to_lowercase().contains(&typed))
        })
        .collect();
    // Those without a name last.
    found.sort_by_cached_key(|member| {
        let name = member.name.to_lowercase();
        (Some(&*member.id) != me, name.is_empty(), name)
    });
    found
}

/// What to type for a member, and whether that says who it is by itself.
pub(super) fn written(member: &Member, all: &[Member]) -> (String, bool) {
    if member.handle_is_enough {
        return (format!("@{}", member.handle), true);
    }
    let one_line = |name: &str| name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = one_line(&member.name);
    let same = |other: &Member| other.id != member.id && one_line(&other.name) == name;
    let name = match all.iter().any(same) && !member.handle.is_empty() {
        true => member.handle.clone(),
        false => name,
    };
    match name.starts_with('@') {
        true => (name, false),
        false => (format!("@{name}"), false),
    }
}

/// What was said lately in a chat stands in for a list of its members.
pub(super) fn from_senders(store: &super::store::ChatStore, chat: i64) -> Result<Vec<Member>> {
    let senders = store.senders(chat)?.into_iter();
    Ok(senders
        .map(|(id, name)| Member {
            id,
            name,
            ..Member::default()
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(id: &str, name: &str, handle: &str) -> Member {
        Member {
            id: id.into(),
            name: name.into(),
            handle: handle.into(),
            handle_is_enough: false,
        }
    }

    #[test]
    fn the_likeliest_come_first() {
        let all = [
            member("1", "Roberta Ada", ""),
            member("2", "Ada", "@ada2:x"),
            member("3", "Adam", "@adam:x"),
            member("4", "Canada", ""),
            member("5", "Bob", "@ada_b:x"),
            member("me", "Ada", ""),
        ];
        let ids = |typed: &str, recent: &[Member]| {
            let found = matching(&all, recent, typed, Some("me")).into_iter();
            found.map(|member| member.id).collect::<Vec<_>>()
        };
        assert_eq!(ids("ada", &[]), ["2", "3", "5", "1", "4"]);
        assert_eq!(ids("ADA", &all[2..3]), ["3", "2", "5", "1", "4"]);
        assert_eq!(ids("", &all[3..4])[0], "4");
        assert_eq!(ids("zoe", &[]), [""; 0]);
    }

    #[test]
    fn a_name_two_have_is_not_enough() {
        let all = [
            member("1", "Ada  L", "@ada:x"),
            member("2", "Bob", "@bob:x"),
            member("3", "Bob", "@bob:y"),
            member("4", "@zoe:x", "@zoe:x"),
        ];
        let written = |at: usize| super::written(&all[at], &all).0;
        assert_eq!(written(0), "@Ada L");
        assert_eq!(written(1), "@bob:x");
        assert_eq!(written(3), "@zoe:x");
        let named = Member {
            handle_is_enough: true,
            ..member("5", "Cleo", "cleo")
        };
        assert_eq!(super::written(&named, &all), ("@cleo".into(), true));
    }
}
