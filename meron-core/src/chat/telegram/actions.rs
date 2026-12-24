//! Getting into chats and out of them, and where they are listed.

use anyhow::{Context, Result, anyhow, bail};
use grammers_mtsender::InvocationError;
use grammers_tl_types as tl;

use super::TelegramAdapter;
use super::convert::{Converter, peer_key, user_key};
use super::rpc::{call, fetch};
use crate::chat::adapter::{Action, ChangeBatch, Member, Sink};
use crate::chat::model::{Change, ConversationKind, ConversationPatch};

/// The archive is a folder to Telegram.
const ARCHIVE: i32 = 1;

/// Where a chat is.
#[derive(Debug, PartialEq)]
enum Address {
    Username(String),
    /// With the country code, in digits.
    Phone(String),
    /// What a link to a private group has instead of a name.
    Invitation(String),
}

/// As many members as Telegram lists at once.
const MANY: i32 = 200;

impl Address {
    fn read(typed: &str) -> Option<Self> {
        let typed = typed.trim();
        let bare = typed
            .strip_prefix("https://")
            .or_else(|| typed.strip_prefix("http://"))
            .unwrap_or(typed);
        let link = ["t.me/", "telegram.me/", "telegram.dog/"]
            .into_iter()
            .find_map(|site| bare.strip_prefix(site));
        let is_name = |name: &str| {
            !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        };
        let digits = |phone: &str| {
            let plain = |c: &char| !matches!(c, ' ' | '-' | '(' | ')' | '.');
            let digits: String = phone.chars().filter(plain).collect();
            let is_phone = digits.len() >= 7 && digits.bytes().all(|b| b.is_ascii_digit());
            is_phone.then_some(digits)
        };
        let Some(link) = link else {
            if let Some(phone) = typed.strip_prefix('+') {
                return digits(phone).map(Self::Phone);
            }
            let name = typed.strip_prefix('@').unwrap_or(typed);
            return is_name(name).then(|| Self::Username(name.into()));
        };
        let link = link.split(['?', '#']).next()?.trim_end_matches('/');
        if let Some(invitation) = link.strip_prefix("joinchat/") {
            return Some(Self::Invitation(invitation.into()));
        }
        if let Some(rest) = link.strip_prefix('+') {
            // One to a phone number looks the same.
            return Some(match digits(rest) {
                Some(phone) => Self::Phone(phone),
                None => Self::Invitation(rest.into()),
            });
        }
        // Links to a message have its number after that, and those to a page
        // that shows a channel begin with an "s".
        let mut parts = link.split('/');
        let name = parts.next().filter(|name| *name != "s").or(parts.next())?;
        // To a message in a private group, which says nothing to others.
        (name != "c" && is_name(name)).then(|| Self::Username(name.into()))
    }
}

/// In words, where Telegram's own name for it says little.
fn explained(err: InvocationError) -> anyhow::Error {
    let words = [
        ("USERNAME_NOT_OCCUPIED", "Nobody on Telegram has this name."),
        ("USERNAME_INVALID", "Nobody on Telegram has this name."),
        (
            "PHONE_NOT_OCCUPIED",
            "Nobody with this number can be found on Telegram.",
        ),
        ("INVITE_HASH_EXPIRED", "This invitation has expired."),
        ("INVITE_HASH_INVALID", "There is no such invitation."),
        (
            "INVITE_REQUEST_SENT",
            "You asked to join. An admin has to agree first.",
        ),
        (
            "CHANNELS_TOO_MUCH",
            "You are in too many groups and channels.",
        ),
        ("USERS_TOO_MUCH", "The group is full."),
        (
            "CHAT_ADMIN_REQUIRED",
            "Only admins can see who is in this chat.",
        ),
        (
            "CHANNEL_PRIVATE",
            "This group is private, or you were removed from it.",
        ),
        (
            "PINNED_DIALOGS_TOO_MUCH",
            "You have pinned as many chats as Telegram allows.",
        ),
        (
            "USER_CREATOR",
            "You own this. Hand it over to somebody else first, on your phone.",
        ),
    ];
    match words.iter().find(|(name, _)| err.is(name)) {
        Some((_, words)) => anyhow!("{words}"),
        None => err.into(),
    }
}

impl TelegramAdapter {
    pub(super) async fn do_action(&self, action: Action, sink: Sink) -> Result<Option<String>> {
        let rpc = &*self.rpc;
        let address = |conversation: &str| {
            let peer = self.peers.input_peer(conversation);
            peer.context("the conversation can't be addressed yet")
        };
        let patch = match action {
            Action::Join { address } => return self.join(&address, sink).await,
            Action::WriteTo { actor } => return self.write_to(&actor, sink).await,
            Action::Accept { .. } | Action::Decline { .. } => {
                bail!("Telegram has no such invitations")
            }
            Action::Leave { conversation } => {
                self.peers.leave(&conversation);
                if let Err(err) = self.leave(&conversation).await {
                    self.peers.stay(&conversation);
                    return Err(err);
                }
                let left = Change::ConversationLeft(conversation);
                self.commit(&sink, ChangeBatch::new(vec![left])).await?;
                return Ok(None);
            }
            Action::Mute {
                conversation,
                muted,
            } => {
                let peer = tl::types::InputNotifyPeer {
                    peer: address(&conversation)?,
                };
                // What isn't said goes back to how it is for all chats.
                let request = tl::functions::account::GetNotifySettings {
                    peer: peer.clone().into(),
                };
                let tl::enums::PeerNotifySettings::Settings(now) = fetch(rpc, &request).await?;
                let request = tl::functions::account::UpdateNotifySettings {
                    peer: peer.into(),
                    settings: tl::types::InputPeerNotifySettings {
                        show_previews: now.show_previews,
                        silent: now.silent,
                        mute_until: Some(if muted { i32::MAX } else { 0 }),
                        sound: now.other_sound,
                        stories_muted: now.stories_muted,
                        stories_hide_sender: now.stories_hide_sender,
                        stories_sound: now.stories_other_sound,
                    }
                    .into(),
                };
                call(rpc, &request).await.map_err(explained)?;
                ConversationPatch {
                    muted_until: Some(if muted { i64::MAX } else { 0 }),
                    ..ConversationPatch::new(conversation)
                }
            }
            Action::Pin {
                conversation,
                pinned,
            } => {
                let request = tl::functions::messages::ToggleDialogPin {
                    pinned,
                    peer: tl::types::InputDialogPeer {
                        peer: address(&conversation)?,
                    }
                    .into(),
                };
                call(rpc, &request).await.map_err(explained)?;
                ConversationPatch {
                    pinned: Some(pinned),
                    ..ConversationPatch::new(conversation)
                }
            }
            Action::Archive {
                conversation,
                archived,
            } => {
                let peer = tl::types::InputFolderPeer {
                    peer: address(&conversation)?,
                    folder_id: if archived { ARCHIVE } else { 0 },
                };
                let request = tl::functions::folders::EditPeerFolders {
                    folder_peers: vec![peer.into()],
                };
                call(rpc, &request).await.map_err(explained)?;
                ConversationPatch {
                    archived: Some(archived),
                    // Each has its own pinned chats.
                    pinned: Some(false),
                    ..ConversationPatch::new(conversation)
                }
            }
        };
        let batch = ChangeBatch::new(vec![Change::ConversationUpdated(patch)]);
        self.commit(&sink, batch).await?;
        Ok(None)
    }

    async fn leave(&self, conversation: &str) -> Result<()> {
        let rpc = &*self.rpc;
        let id = conversation.get(1..).and_then(|id| id.parse().ok());
        let id: i64 = id.context("not a Telegram chat")?;
        let answer = match conversation.as_bytes()[0] {
            b'c' => {
                let channel = self.peers.input_channel(id);
                let channel = channel.context("the conversation can't be addressed yet")?;
                call(rpc, &tl::functions::channels::LeaveChannel { channel }).await
            }
            b'g' => {
                let request = tl::functions::messages::DeleteChatUser {
                    revoke_history: false,
                    chat_id: id,
                    user_id: tl::enums::InputUser::UserSelf,
                };
                call(rpc, &request).await
            }
            _ => bail!("A chat with one person can't be left."),
        };
        match answer {
            // Left, or removed, already.
            Err(err) if err.is("USER_NOT_PARTICIPANT") || err.is("CHANNEL_PRIVATE") => Ok(()),
            answer => answer.map(drop).map_err(explained),
        }
    }

    /// Show the chat with a person, by their key or their @name.
    async fn write_to(&self, actor: &str, sink: Sink) -> Result<Option<String>> {
        let mut converter = Converter::new(self.self_id()?, &self.peers);
        let key = match actor.strip_prefix('@') {
            Some(username) => {
                let request = tl::functions::contacts::ResolveUsername {
                    username: username.into(),
                    referer: None,
                };
                let found = fetch(&*self.rpc, &request).await.map_err(explained)?;
                let tl::enums::contacts::ResolvedPeer::Peer(found) = found;
                // Joining is more than whoever looks at a name asked for.
                if !matches!(found.peer, tl::enums::Peer::User(_)) {
                    bail!("{actor} is a group or channel, not a person.");
                }
                if peer_key(&found.peer) == format!("u{}", self.self_id()?) {
                    bail!("That is you.");
                }
                converter.users(found.users);
                // With what it takes to address it.
                self.commit(&sink, converter.batch).await?;
                converter = Converter::new(self.self_id()?, &self.peers);
                peer_key(&found.peer)
            }
            None => actor.to_string(),
        };
        if !key.starts_with('u') || self.peers.input_peer(&key).is_none() {
            bail!("Telegram doesn't let Meron write to them yet.");
        }
        converter.push(Change::Conversation(ConversationPatch {
            kind: Some(ConversationKind::Direct),
            joined: Some(true),
            ..ConversationPatch::new(&key)
        }));
        self.may_have_more(&mut converter, &key)?;
        self.commit(&sink, converter.batch).await?;
        Ok(Some(key))
    }

    /// Join a group or channel, or show the chat with a person.
    async fn join(&self, typed: &str, sink: Sink) -> Result<Option<String>> {
        let rpc = &*self.rpc;
        let address = Address::read(typed).context(
            "That isn't an address. It can be a @name, a phone number with its country code, or \
             a t.me link.",
        )?;
        self.peers.forget_left();
        let mut converter = Converter::new(self.self_id()?, &self.peers);
        let found = match address {
            Address::Invitation(hash) => {
                let request = tl::functions::messages::CheckChatInvite { hash: hash.clone() };
                let key = match fetch(rpc, &request).await.map_err(explained)? {
                    tl::enums::ChatInvite::Already(already) => {
                        let key = chat_key(&already.chat);
                        converter.chats(vec![already.chat]);
                        key
                    }
                    _ => {
                        let request = tl::functions::messages::ImportChatInvite { hash };
                        let joined = call(rpc, &request).await.map_err(explained)?;
                        took_in(&mut converter, joined)?
                    }
                };
                let key = key.context("Telegram didn't name the chat")?;
                self.may_have_more(&mut converter, &key)?;
                self.commit(&sink, converter.batch).await?;
                return Ok(Some(key));
            }
            Address::Username(username) => {
                let request = tl::functions::contacts::ResolveUsername {
                    username,
                    referer: None,
                };
                fetch(rpc, &request).await
            }
            Address::Phone(phone) => {
                fetch(rpc, &tl::functions::contacts::ResolvePhone { phone }).await
            }
        };
        let tl::enums::contacts::ResolvedPeer::Peer(found) = found.map_err(explained)?;
        let key = peer_key(&found.peer);
        converter.users(found.users);
        let in_it = found.chats.iter().any(|chat| match chat {
            tl::enums::Chat::Channel(chat) => !chat.left,
            _ => false,
        });
        converter.chats(found.chats);
        // With what it takes to address it.
        self.commit(&sink, converter.batch).await?;
        let mut converter = Converter::new(self.self_id()?, &self.peers);
        match &found.peer {
            tl::enums::Peer::User(_) => {
                converter.push(Change::Conversation(ConversationPatch {
                    kind: Some(ConversationKind::Direct),
                    joined: Some(true),
                    ..ConversationPatch::new(&key)
                }));
            }
            tl::enums::Peer::Channel(peer) if !in_it => {
                let channel = self.peers.input_channel(peer.channel_id);
                let channel = channel.context("the chat can't be addressed")?;
                let request = tl::functions::channels::JoinChannel { channel };
                let joined = call(rpc, &request).await.map_err(explained)?;
                took_in(&mut converter, joined)?;
            }
            _ => {}
        }
        self.may_have_more(&mut converter, &key)?;
        self.commit(&sink, converter.batch).await?;
        Ok(Some(key))
    }

    pub(super) async fn find_members(
        &self,
        conversation: &str,
        typed: &str,
        many: bool,
        sink: Sink,
    ) -> Result<(Vec<Member>, bool)> {
        use tl::enums::{
            ChannelParticipant as One, ChannelParticipantsFilter, ChatFull, ChatParticipants, Peer,
            channels::ChannelParticipants,
        };
        let rpc = &*self.rpc;
        let id = conversation.get(1..).and_then(|id| id.parse().ok());
        let id: i64 = id.context("not a Telegram chat")?;
        let (mut users, all) = match conversation.as_bytes()[0] {
            b'c' => {
                let channel = self.peers.input_channel(id);
                let q = typed.to_string();
                let filter = match many {
                    true if q.is_empty() => ChannelParticipantsFilter::ChannelParticipantsRecent,
                    true => tl::types::ChannelParticipantsSearch { q }.into(),
                    false => tl::types::ChannelParticipantsMentions {
                        q: Some(q).filter(|typed| !typed.is_empty()),
                        top_msg_id: None,
                    }
                    .into(),
                };
                let request = tl::functions::channels::GetParticipants {
                    channel: channel.context("the conversation can't be addressed yet")?,
                    filter,
                    offset: 0,
                    limit: if many { MANY } else { 30 },
                    hash: 0,
                };
                match fetch(rpc, &request).await.map_err(explained)? {
                    ChannelParticipants::Participants(found) => {
                        let all = many && typed.is_empty() && found.count <= MANY;
                        let there = found.participants.iter().filter_map(|one| match one {
                            One::Participant(one) => Some(one.user_id),
                            One::ParticipantSelf(one) => Some(one.user_id),
                            One::Creator(one) => Some(one.user_id),
                            One::Admin(one) => Some(one.user_id),
                            One::Banned(tl::types::ChannelParticipantBanned {
                                left: false,
                                peer: Peer::User(user),
                                ..
                            }) => Some(user.user_id),
                            One::Banned(_) | One::Left(_) => None,
                        });
                        let there: Vec<i64> = there.collect();
                        // Whoever let them in comes along, and may have left.
                        let mut users = found.users;
                        users.retain(|user| there.contains(&user.id()));
                        (users, all)
                    }
                    ChannelParticipants::NotModified => (Vec::new(), false),
                }
            }
            b'g' => {
                let request = tl::functions::messages::GetFullChat { chat_id: id };
                let tl::enums::messages::ChatFull::Full(full) = fetch(rpc, &request).await?;
                let ChatFull::Full(chat) = full.full_chat else {
                    bail!("not a group");
                };
                let ChatParticipants::Participants(there) = chat.participants else {
                    bail!("this group doesn't say who is in it");
                };
                let there: Vec<i64> = there.participants.iter().map(|one| one.user_id()).collect();
                let mut users = full.users;
                users.retain(|user| there.contains(&user.id()));
                (users, true)
            }
            _ => bail!("not a group"),
        };
        users.retain(|user| matches!(user, tl::enums::User::User(user) if !user.deleted));
        let members = users.iter().filter_map(|user| {
            let tl::enums::User::User(user) = user else {
                return None;
            };
            let names = [&user.first_name, &user.last_name];
            let names: Vec<&str> = names
                .into_iter()
                .flatten()
                .map(|name| name.trim())
                .collect();
            // Some have several, of which one is shown.
            let more = user.usernames.iter().flatten();
            let mut more = more.filter_map(|name| match name {
                tl::enums::Username::Username(name) if name.active => Some(name.username.clone()),
                _ => None,
            });
            let username = user.username.clone().or_else(|| more.next());
            Some(Member {
                id: user_key(user.id),
                name: names.join(" ").trim().into(),
                handle_is_enough: username.is_some(),
                handle: username.unwrap_or_default(),
            })
        });
        let members = members.collect();
        // With what it takes to mention those without a username.
        let mut converter = Converter::new(self.self_id()?, &self.peers);
        converter.users(users);
        self.commit(&sink, converter.batch).await?;
        Ok((members, all))
    }

    /// Have what was said in a chat before fetched when it is opened.
    fn may_have_more(&self, converter: &mut Converter<'_>, conversation: &str) -> Result<()> {
        if self.store.synced_position(conversation)?.is_none() {
            converter.push(Change::Gap {
                conversation: conversation.into(),
                after: None,
                before: None,
            });
        }
        Ok(())
    }
}

fn chat_key(chat: &tl::enums::Chat) -> Option<String> {
    use tl::enums::Chat;
    Some(match chat {
        Chat::Chat(chat) => format!("g{}", chat.id),
        Chat::Channel(chat) => format!("c{}", chat.id),
        _ => return None,
    })
}

/// Take in what joining a chat brought. Its messages come as updates do.
fn took_in(
    converter: &mut Converter<'_>,
    joined: tl::enums::messages::ChatInviteJoinResult,
) -> Result<Option<String>> {
    use tl::enums::{Updates, messages::ChatInviteJoinResult};
    let ChatInviteJoinResult::Ok(joined) = joined else {
        bail!("This group asks something of those who join. Join it on your phone.");
    };
    let chats = match joined.updates {
        Updates::Updates(updates) => updates.chats,
        Updates::Combined(updates) => updates.chats,
        _ => Vec::new(),
    };
    let key = chats.first().and_then(chat_key);
    converter.chats(chats);
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chats_have_many_addresses() {
        let name = |name: &str| Some(Address::Username(name.into()));
        assert_eq!(Address::read(" @ada_l "), name("ada_l"));
        assert_eq!(Address::read("ada_l"), name("ada_l"));
        assert_eq!(
            Address::read("https://t.me/garden/12?single"),
            name("garden")
        );
        assert_eq!(Address::read("t.me/s/garden"), name("garden"));
        let phone = |phone: &str| Some(Address::Phone(phone.into()));
        assert_eq!(Address::read("+1 (555) 010-0100"), phone("15550100100"));
        assert_eq!(
            Address::read("https://t.me/+15550100100"),
            phone("15550100100")
        );
        let invitation = |hash: &str| Some(Address::Invitation(hash.into()));
        assert_eq!(
            Address::read("https://t.me/+AbC_d-1"),
            invitation("AbC_d-1")
        );
        assert_eq!(Address::read("t.me/joinchat/AbC"), invitation("AbC"));
        for wrong in [
            "",
            "@",
            "two words",
            "+12",
            "https://t.me/c/123/4",
            "https://example.org/a",
        ] {
            assert_eq!(Address::read(wrong), None, "{wrong}");
        }
    }
}
