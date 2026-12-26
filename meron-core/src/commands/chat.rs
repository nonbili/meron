//! Chat accounts and their messages (`chat.*`), on hosts that run them.

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

use super::{
    ChatAnswerParams, ChatDeleteParams, ChatDownloadParams, ChatEditParams, ChatFetchParams,
    ChatForwardParams, ChatJoinParams, ChatLeaveParams, ChatListParams, ChatMembersParams,
    ChatMention, ChatMessageParams, ChatMessagesParams, ChatReactParams, ChatSaveDraftParams,
    ChatSearchParams, ChatSendParams, ChatSetAccountParams, ChatSetParams, ChatSignInParams,
    ChatSignOutParams, ChatTypingParams, ChatVerifyParams, ChatWriteToParams, NoParams, parse,
};
use crate::chat::adapter::{Action, VerifyInput, VerifyStep};
use crate::chat::forward;
use crate::chat::markup;
use crate::chat::model::{Forwarded, Original};
use crate::chat::search::{self, SearchHit};
use crate::chat::service::Chats;
use crate::chat::store::{Draft, name_of, source_id};
use crate::chat::text::keep_entities;
use crate::chat::view::{
    self, ChatAccount, ChatAccounts, ChatEmoji, ChatFile, ChatFolder, ChatHit, ChatHits,
    ChatJoined, ChatList, ChatMember, ChatMembers, ChatSignInStep, ChatVerifyStep,
};
use crate::chat::{
    AuthInput, AuthStep, ChatStore, Command, Content, Entity, EntityKind, Media, MediaKind,
    MessageRow, RemoteRef,
};
use crate::engine::Engine;
use crate::log::Level;

/// How many messages to ask the service for at a time.
const FETCH: u32 = 50;
/// How many messages a search in one chat finds, to step through.
const FOUND_IN_CHAT: u32 = 1000;
const MAX_PAGE: u32 = 200;
/// How many characters every service takes along with a file.
const LONGEST_CAPTION: usize = 1024;

pub(super) async fn dispatch(engine: &Arc<Engine>, command: &str, params: &Value) -> Result<Value> {
    let chats = engine.chats.get();
    if command == "chat.accounts" {
        parse::<NoParams>(command, params)?;
        if chats.is_none() {
            return Ok(serde_json::to_value(ChatAccounts::default())?);
        }
    }
    run(chats.context("Chat isn't available here")?, command, params).await
}

pub(crate) async fn run(chats: &Chats, command: &str, params: &Value) -> Result<Value> {
    match command {
        "chat.accounts" => return Ok(serde_json::to_value(accounts(chats).await?)?),
        "chat.signIn" => {
            let step = sign_in(chats, parse(command, params)?).await?;
            return Ok(serde_json::to_value(step)?);
        }
        "chat.signOut" => {
            let p: ChatSignOutParams = parse(command, params)?;
            chats.sign_out(&p.account_id, p.anyway).await?;
        }
        "chat.list" => {
            let p: ChatListParams = parse(command, params)?;
            return Ok(serde_json::to_value(list(chats, p).await?)?);
        }
        "chat.messages" => {
            let p: ChatMessagesParams = parse(command, params)?;
            let account = p.account_id.clone();
            let offers = chats.offers(&account)?;
            let look_up_links = chats.looks_up_links(&account)?;
            let page = on(chats, &p.account_id, move |store| {
                let limit = p.limit.clamp(1, MAX_PAGE);
                view::page(
                    store,
                    &account,
                    p.chat_id,
                    &p.thread,
                    &p.before,
                    limit,
                    now_ms(),
                    offers,
                    look_up_links,
                )
            });
            return Ok(serde_json::to_value(page.await?)?);
        }
        "chat.fetch" => fetch(chats, parse(command, params)?).await?,
        "chat.join" => {
            let p: ChatJoinParams = parse(command, params)?;
            let address = p.address;
            let chat = chats.act(&p.account_id, Action::Join { address }).await?;
            let chat_id = chat.unwrap_or(0);
            return Ok(serde_json::to_value(ChatJoined { chat_id })?);
        }
        "chat.writeTo" => {
            let p: ChatWriteToParams = parse(command, params)?;
            let chat_id = chats.write_to(&p.account_id, p.actor).await?;
            return Ok(serde_json::to_value(ChatJoined { chat_id })?);
        }
        "chat.answerInvitation" => {
            let p: ChatAnswerParams = parse(command, params)?;
            let find = move |store: &ChatStore| conversation(store, p.chat_id);
            let conversation = on(chats, &p.account_id, find).await?;
            let action = match p.accept {
                true => Action::Accept { conversation },
                false => Action::Decline {
                    conversation,
                    block: p.block.unwrap_or(false),
                },
            };
            chats.act(&p.account_id, action).await?;
        }
        "chat.members" => {
            let p: ChatMembersParams = parse(command, params)?;
            if p.all {
                let found = chats.everybody(&p.account_id, p.chat_id, &p.typed).await?;
                return Ok(serde_json::to_value(found)?);
            }
            let found = chats.members(&p.account_id, p.chat_id, &p.typed).await?;
            let members = found.into_iter().map(|(member, text, enough)| ChatMember {
                actor: member.id.clone(),
                id: if enough { String::new() } else { member.id },
                name: member.name,
                handle: member.handle,
                text,
                is_self: false,
                avatar: String::new(),
            });
            let found = ChatMembers {
                members: members.collect(),
                complete: false,
            };
            return Ok(serde_json::to_value(found)?);
        }
        "chat.typing" => {
            let p: ChatTypingParams = parse(command, params)?;
            let find = move |store: &ChatStore| conversation(store, p.chat_id);
            let conversation = on(chats, &p.account_id, find).await?;
            chats.typing(&p.account_id, &conversation, p.typing).await;
        }
        "chat.set" => {
            let p: ChatSetParams = parse(command, params)?;
            let find = move |store: &ChatStore| conversation(store, p.chat_id);
            let chat = on(chats, &p.account_id, find).await?;
            let conversation = || chat.clone();
            let actions = [
                p.muted.map(|muted| Action::Mute {
                    conversation: conversation(),
                    muted,
                }),
                p.pinned.map(|pinned| Action::Pin {
                    conversation: conversation(),
                    pinned,
                }),
                p.archived.map(|archived| Action::Archive {
                    conversation: conversation(),
                    archived,
                }),
            ];
            for action in actions.into_iter().flatten() {
                chats.act(&p.account_id, action).await?;
            }
        }
        "chat.setAccount" => {
            let p: ChatSetAccountParams = parse(command, params)?;
            if let Some(muted) = p.muted {
                chats.set_muted(&p.account_id, muted).await?;
            }
            if let Some(paused) = p.paused {
                chats.set_paused(&p.account_id, paused).await?;
            }
            if let Some(wallpaper) = p.wallpaper {
                // As those of mail accounts.
                super::account_settings::chat_wallpaper(Some(&serde_json::to_value(&wallpaper)?))?;
                chats.set_wallpaper(&p.account_id, &wallpaper).await?;
            }
        }
        "chat.leave" => {
            let p: ChatLeaveParams = parse(command, params)?;
            let find = move |store: &ChatStore| conversation(store, p.chat_id);
            let conversation = on(chats, &p.account_id, find).await?;
            chats
                .act(&p.account_id, Action::Leave { conversation })
                .await?;
        }
        "chat.verify" => {
            let step = verify(chats, parse(command, params)?).await?;
            return Ok(serde_json::to_value(step)?);
        }
        "chat.search" => {
            let p: ChatSearchParams = parse(command, params)?;
            return Ok(serde_json::to_value(search(chats, p).await?)?);
        }
        "chat.send" => {
            let p: ChatSendParams = parse(command, params)?;
            let account = p.account_id.clone();
            chats.refuse_paused(&account)?;
            let blocks = chats.has_blocks(&account)?;
            let id = on(chats, &account, move |store| send(store, p, blocks));
            return Ok(json!({ "ok": true, "message_id": id.await? }));
        }
        "chat.forward" => forward_message(chats, parse(command, params)?).await?,
        "chat.saveDraft" => {
            let p: ChatSaveDraftParams = parse(command, params)?;
            let draft = Draft {
                text: p.text,
                mentions: serde_json::to_string(&p.mentions)?,
                reply_to: Some(p.reply_to).filter(|id| *id != 0),
            };
            let save = move |store: &ChatStore| store.save_draft(p.chat_id, &p.thread, &draft);
            on(chats, &p.account_id, save).await?;
        }
        "chat.download" => {
            let p: ChatDownloadParams = parse(command, params)?;
            let download = chats.download(&p.account_id, p.message_id, p.index, &p.id);
            let file = download.await?;
            return Ok(serde_json::to_value(ChatFile { file })?);
        }
        "chat.edit" => {
            let p: ChatEditParams = parse(command, params)?;
            if p.text.trim().is_empty() {
                bail!("There is nothing to send");
            }
            let blocks = chats.has_blocks(&p.account_id)?;
            change(
                chats,
                p.account_id,
                p.message_id,
                move |conversation, row| {
                    Ok(Command::Edit {
                        conversation,
                        target: target(row)?,
                        content: edited(&row.content, &p.text, p.markup, &p.mentions, blocks),
                    })
                },
            )
            .await?;
        }
        "chat.delete" => {
            let p: ChatDeleteParams = parse(command, params)?;
            change(
                chats,
                p.account_id,
                p.message_id,
                move |conversation, row| {
                    Ok(Command::Delete {
                        conversation,
                        targets: vec![target(row)?],
                        for_everyone: p.for_everyone,
                    })
                },
            )
            .await?;
        }
        "chat.react" => {
            let p: ChatReactParams = parse(command, params)?;
            change(
                chats,
                p.account_id,
                p.message_id,
                move |conversation, row| {
                    Ok(Command::React {
                        conversation,
                        target: target(row)?,
                        key: p.key,
                        added: p.added,
                    })
                },
            )
            .await?;
        }
        "chat.markRead" => {
            let p: ChatMessageParams = parse(command, params)?;
            change(chats, p.account_id, p.message_id, |conversation, row| {
                // One not sent yet has no place in the chat, and would count as
                // reading whatever comes.
                target(row)?;
                Ok(Command::MarkRead {
                    conversation,
                    position: row.position,
                })
            })
            .await?;
        }
        "chat.resend" | "chat.discard" => {
            let p: ChatMessageParams = parse(command, params)?;
            let again = command == "chat.resend";
            if again {
                chats.refuse_paused(&p.account_id)?;
            }
            on(chats, &p.account_id, move |store| match again {
                true => store.resend(p.message_id),
                false => store.discard(p.message_id),
            })
            .await?;
        }
        other => bail!("unknown command: {other}"),
    }
    Ok(json!({ "ok": true }))
}

/// What a message becomes when changed into `text`.
fn edited(old: &Content, text: &str, marked: bool, named: &[ChatMention], blocks: bool) -> Content {
    let typed = marked.then(|| markup::write(old, blocks)).flatten();
    let typed = typed.map(|(text, entities)| Content {
        entities,
        ..Content::text(text)
    });
    let mut kept = match (marked, &typed) {
        (true, Some(typed)) => keep_entities(typed, text),
        // It was changed elsewhere, into something that can't be typed.
        (true, None) => Vec::new(),
        (false, _) => keep_entities(old, text),
    };
    let mut new = mentions(text, named);
    new.retain(|new| {
        let is_same = |old: &Entity| {
            matches!(old.kind, EntityKind::Mention { .. })
                && old.start < new.end
                && new.start < old.end
        };
        !kept.iter().any(is_same)
    });
    kept.extend(new);
    match marked {
        true => markup::read(text, kept, blocks),
        false => Content {
            entities: kept,
            ..Content::text(text)
        },
    }
}

fn mentions(text: &str, named: &[ChatMention]) -> Vec<Entity> {
    let people = named.iter().map(|one| (one.text.clone(), one.id.clone()));
    markup::mentions(text, &people.collect::<Vec<_>>())
}

/// Queue a message, and one for each file. The words go with the first file, if
/// they fit there. Returns the id of the first message.
fn send(store: &ChatStore, p: ChatSendParams, blocks: bool) -> Result<i64> {
    if p.text.trim().is_empty() && p.files.is_empty() {
        bail!("There is nothing to send");
    }
    let conversation = conversation(store, p.chat_id)?;
    let written_in = p.thread.clone();
    let mut thread = Some(p.thread).filter(|thread| !thread.is_empty());
    let mut reply_to = None;
    if p.reply_to != 0 {
        let answered = message(store, p.reply_to)?;
        reply_to = Some(target(&answered)?);
        // Only the first says what it answers, but all belong there.
        thread = thread.or(Some(answered.thread).filter(|thread| !thread.is_empty()));
    }
    // All of them before any is on its way.
    let mut files = Vec::new();
    for file in &p.files {
        match store.import_file(Path::new(&file.path), &file.name, &file.mime) {
            Ok(media) => files.push(Media {
                kind: sound_kind(media.kind, file.voice),
                width: file.width,
                height: file.height,
                duration_ms: file.duration_ms.max(0),
                ..media
            }),
            Err(err) => {
                store.drop_outgoing(&files);
                return Err(err);
            }
        }
    }
    let named = mentions(&p.text, &p.mentions);
    let words = match p.markup {
        true => markup::read(&p.text, named, blocks),
        false => Content {
            entities: named,
            ..Content::text(p.text)
        },
    };
    let commands = apart(words, files)
        .into_iter()
        .map(|content| Command::Send {
            conversation: conversation.clone(),
            content,
            reply_to: reply_to.take(),
            thread: thread.clone(),
        });
    let ids = store.enqueue_all(commands.collect(), now_ms())?;
    // It is on its way, whatever becomes of the draft: an error here would have
    // it sent twice.
    if let Err(err) = store.save_draft(p.chat_id, &written_in, &Draft::default()) {
        crate::mlog!(Level::Warn, "chat", "a sent draft stays: {err:#}");
    }
    Ok(ids.into_iter().flatten().next().unwrap_or(0))
}

/// What to send a file as: its type doesn't tell a voice message from music.
fn sound_kind(kind: MediaKind, voice: bool) -> MediaKind {
    match kind {
        MediaKind::Audio if voice => MediaKind::Voice,
        _ => kind,
    }
}

/// The messages it takes to say something with files: one to each.
fn apart(mut words: Content, files: Vec<Media>) -> Vec<Content> {
    let mut contents = Vec::new();
    if files.is_empty() || words.text.encode_utf16().count() > LONGEST_CAPTION {
        contents.push(std::mem::take(&mut words));
    }
    for file in files {
        contents.push(Content {
            media: vec![file],
            ..std::mem::take(&mut words)
        });
    }
    contents
}

async fn forward_message(chats: &Chats, p: ChatForwardParams) -> Result<()> {
    chats.refuse_paused(&p.to_account_id)?;
    let find = move |store: &ChatStore| {
        let row = message(store, p.message_id)?;
        let chat = store.conversation(row.conversation_id)?;
        Ok((row, chat.context("The chat is gone")?))
    };
    let (row, chat) = on(chats, &p.account_id, find).await?;
    if chat.capabilities.protected || !view::can_forward(row.state, &row.content) {
        bail!("This message can't be forwarded");
    }
    let find = move |store: &ChatStore| store.conversation(p.to_chat_id);
    let to = on(chats, &p.to_account_id, find).await?;
    let to = to.context("The chat is gone")?;
    let may = to.capabilities;
    if !to.joined
        || to.requested
        || to.invited_by.is_some()
        || !may.send
        || !(may.send_media || row.content.media.is_empty())
    {
        bail!("You can't send this there");
    }
    let original = match p.account_id == p.to_account_id && chats.forwards(&p.account_id)? {
        true => row.refs.first().map(|target| Original {
            conversation: chat.remote_id,
            message: target.clone(),
        }),
        false => None,
    };
    if original.is_none() {
        for (index, media) in row.content.media.iter().enumerate() {
            let id = source_id(media);
            let fetched = chats.download(&p.account_id, p.message_id, index, &id);
            fetched.await?;
        }
    }
    let blocks = chats.has_blocks(&p.to_account_id)?;
    let from = chats.store(&p.account_id)?;
    let queue = move |store: &ChatStore| {
        let mut files = Vec::new();
        for media in &row.content.media {
            let copy = match from.file(row.id, media) {
                Some(path) => {
                    let name = name_of(media, view::media_kind(media.kind));
                    store.import_file(&path, &name, &media.mime)
                }
                // The service has it.
                None if original.is_some() => Ok(media.clone()),
                None => Err(anyhow::anyhow!("The file is gone")),
            };
            match copy {
                Ok(copy) => files.push(Media {
                    kind: sound_kind(copy.kind, media.kind == MediaKind::Voice),
                    width: media.width,
                    height: media.height,
                    duration_ms: media.duration_ms,
                    ..copy
                }),
                Err(err) => {
                    store.drop_outgoing(&files);
                    return Err(err);
                }
            }
        }
        let contents = match original {
            Some(original) => {
                let before = row.content.forwarded.unwrap_or_else(|| Forwarded {
                    author: row.sender.unwrap_or_default(),
                    ..Forwarded::default()
                });
                vec![Content {
                    text: row.content.text,
                    entities: row.content.entities,
                    media: files,
                    forwarded: Some(Forwarded {
                        of: Some(original),
                        ..before
                    }),
                    ..Content::default()
                }]
            }
            None => apart(forward::words(&row.content, blocks), files),
        };
        let commands = contents.into_iter().map(|content| Command::Send {
            conversation: to.remote_id.clone(),
            content,
            reply_to: None,
            thread: None,
        });
        store.enqueue_all(commands.collect(), now_ms())
    };
    on(chats, &p.to_account_id, queue).await?;
    Ok(())
}

fn now_ms() -> i64 {
    crate::chat::runtime::now_ms()
}

/// Work on an account's store, off the async threads.
async fn on<T: Send + 'static>(
    chats: &Chats,
    account: &str,
    work: impl FnOnce(&ChatStore) -> Result<T> + Send + 'static,
) -> Result<T> {
    let store = chats.store(account)?;
    tokio::task::spawn_blocking(move || work(&store)).await?
}

async fn change(
    chats: &Chats,
    account: String,
    id: i64,
    command: impl FnOnce(String, &MessageRow) -> Result<Command> + Send + 'static,
) -> Result<()> {
    chats.refuse_paused(&account)?;
    on(chats, &account, move |store| {
        let row = message(store, id)?;
        let conversation = conversation(store, row.conversation_id)?;
        store.enqueue(command(conversation, &row)?, now_ms())
    })
    .await?;
    Ok(())
}

fn message(store: &ChatStore, id: i64) -> Result<MessageRow> {
    store.message(id)?.context("The message is gone")
}

fn target(row: &MessageRow) -> Result<RemoteRef> {
    let target = row.refs.first().cloned();
    target.context("The message isn't sent yet")
}

fn conversation(store: &ChatStore, id: i64) -> Result<String> {
    let row = store.conversation(id)?;
    Ok(row.context("The chat is gone")?.remote_id)
}

async fn accounts(chats: &Chats) -> Result<ChatAccounts> {
    Ok(ChatAccounts {
        services: chats.services().into_iter().map(Into::into).collect(),
        accounts: chats
            .accounts()
            .await?
            .into_iter()
            .map(|info| ChatAccount {
                id: info.id,
                service: info.service,
                name: info.name,
                unread: info.unread,
                problem: info.problem,
                signed_out: info.signed_out,
                muted: info.muted,
                paused: info.paused,
                can_download: info.can_download,
                can_join: info.offers.join,
                can_mute: info.offers.mute,
                can_pin: info.offers.pin,
                can_archive: info.offers.archive,
                can_leave: info.offers.leave,
                can_leave_direct: info.offers.leave_direct,
                can_quote: info.offers.blocks,
                trust: info.trust.as_str().into(),
                locked: info.locked,
                avatar: info.avatar,
                wallpaper: info.wallpaper,
            })
            .collect(),
    })
}

async fn verify(chats: &Chats, p: ChatVerifyParams) -> Result<ChatVerifyStep> {
    let input = match p.input.as_str() {
        "start" => VerifyInput::Start,
        "poll" => VerifyInput::Poll,
        "same" => VerifyInput::Same,
        "different" => VerifyInput::Different,
        "cancel" => VerifyInput::Cancel,
        "key" => VerifyInput::Key(p.value),
        _ => bail!("verifying has no such step"),
    };
    let (kind, detail, emoji) = match chats.verify(&p.account_id, input).await? {
        VerifyStep::Idle => ("idle", String::new(), Vec::new()),
        VerifyStep::Waiting => ("waiting", String::new(), Vec::new()),
        VerifyStep::Compare(emoji) => ("compare", String::new(), emoji),
        VerifyStep::Confirming => ("confirming", String::new(), Vec::new()),
        VerifyStep::Done => ("done", String::new(), Vec::new()),
        VerifyStep::Cancelled(reason) => ("cancelled", reason, Vec::new()),
        VerifyStep::WrongKey => ("wrong_key", String::new(), Vec::new()),
        VerifyStep::OnlyUnlocked => ("unlocked", String::new(), Vec::new()),
    };
    let emoji = emoji.into_iter();
    Ok(ChatVerifyStep {
        kind: kind.into(),
        detail,
        emoji: emoji
            .map(|(symbol, name)| ChatEmoji { symbol, name })
            .collect(),
    })
}

async fn sign_in(chats: &Chats, p: ChatSignInParams) -> Result<ChatSignInStep> {
    let input = match p.input.as_str() {
        "start" => {
            let (attempt, step) = chats.begin_sign_in(&p.service).await?;
            return Ok(sign_in_step(attempt, step));
        }
        "cancel" => {
            chats.cancel_sign_in(&p.attempt).await?;
            return Ok(ChatSignInStep {
                attempt: p.attempt,
                kind: "cancelled".into(),
                detail: String::new(),
                browser: false,
                resend_after: None,
            });
        }
        "qr" => AuthInput::Qr,
        "browser" => AuthInput::Browser,
        "poll" => AuthInput::Poll,
        "server" => AuthInput::Server(p.value),
        "phone" => AuthInput::Phone(p.value),
        "username" => AuthInput::Username(p.value),
        "code" => AuthInput::Code(p.value),
        "resend" => AuthInput::Resend,
        "password" => AuthInput::Password(p.value),
        "callback" => AuthInput::Callback(p.value),
        _ => bail!("signing in has no such step"),
    };
    let (attempt, step) = chats.continue_sign_in(&p.attempt, input).await?;
    Ok(sign_in_step(attempt, step))
}

fn sign_in_step(attempt: String, step: AuthStep) -> ChatSignInStep {
    let browser = matches!(
        step,
        AuthStep::Username { browser: true } | AuthStep::Password { browser: true, .. }
    );
    let resend_after = match step {
        AuthStep::Code { resend_after, .. } => resend_after,
        _ => None,
    };
    let (kind, detail) = match step {
        AuthStep::Qr { payload, .. } => ("qr", payload),
        AuthStep::Server => ("server", String::new()),
        AuthStep::Phone => ("phone", String::new()),
        AuthStep::Username { .. } => ("username", String::new()),
        AuthStep::Code { hint, .. } => ("code", hint),
        AuthStep::Password { hint, .. } => ("password", hint),
        AuthStep::Browser { url } => ("browser", url),
        AuthStep::Done { name, .. } => ("done", name),
    };
    ChatSignInStep {
        attempt,
        kind: kind.into(),
        detail,
        browser,
        resend_after,
    }
}

async fn list(chats: &Chats, p: ChatListParams) -> Result<ChatList> {
    let account = (!p.account_id.is_empty()).then_some(p.account_id.as_str());
    let stores = chats.stores(account)?;
    let (mut all, folders) = tokio::task::spawn_blocking(move || {
        let now = now_ms();
        let (mut all, mut folders) = (Vec::new(), Vec::new());
        for (account, store) in stores {
            folders.extend(store.containers()?.into_iter().map(|row| ChatFolder {
                account_id: account.clone(),
                id: row.id,
                title: row.title,
                chat_ids: row.conversations,
            }));
            for row in store.conversations(p.archived)? {
                all.push(view::chat(&store, &account, row, now)?);
            }
        }
        anyhow::Ok((all, folders))
    })
    .await??;
    all.sort_by_key(|chat| std::cmp::Reverse((chat.invited, chat.pinned, chat.last_date)));
    Ok(ChatList {
        chats: all,
        folders,
    })
}

/// Get messages that aren't here from the service: those before a message, or
/// the newest.
async fn fetch(chats: &Chats, p: ChatFetchParams) -> Result<()> {
    let (chat, before) = on(chats, &p.account_id, move |store| {
        let before = match p.before {
            0 => None,
            id => Some(message(store, id)?.position).filter(|position| *position < i64::MAX),
        };
        Ok((conversation(store, p.chat_id)?, before))
    })
    .await?;
    if !p.thread.is_empty() {
        return chats.load_thread(&p.account_id, &chat, &p.thread).await;
    }
    chats
        .load_history(&p.account_id, &chat, before, FETCH)
        .await
}

async fn search(chats: &Chats, p: ChatSearchParams) -> Result<ChatHits> {
    let limit = if p.chat_id == 0 { FETCH } else { FOUND_IN_CHAT };
    // One more than wanted tells whether there are more.
    let mut hits = if p.chat_id == 0 {
        let account = (!p.account_id.is_empty()).then_some(p.account_id.as_str());
        let stores = chats.stores(account)?;
        search::search(&stores, &p.query, None, limit + 1).await?
    } else {
        let store = chats.store(&p.account_id)?;
        let rows =
            tokio::task::spawn_blocking(move || store.search_in(p.chat_id, &p.query, limit + 1))
                .await??;
        rows.into_iter()
            .map(|row| SearchHit {
                account: p.account_id.clone(),
                row,
            })
            .collect()
    };
    let more = hits.len() > limit as usize;
    hits.truncate(limit as usize);
    Ok(ChatHits {
        more,
        hits: hits
            .into_iter()
            .map(|hit| ChatHit {
                account_id: hit.account,
                chat_id: hit.row.conversation_id,
                message_id: hit.row.message_id,
                chat_title: hit.row.conversation_title,
                to_self: hit.row.to_self,
                sender_name: hit.row.sender_name,
                date: hit.row.date,
                text: hit.row.text,
            })
            .collect(),
    })
}
