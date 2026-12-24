//! A bare chat client, for trying the adapters before there is a screen for
//! them:
//!
//! ```sh
//! # Telegram, on its test servers
//! export MERON_TELEGRAM_API_ID=... MERON_TELEGRAM_API_HASH=...
//! export MERON_TELEGRAM_TEST_SERVERS=1
//! # Signal, on its staging servers, which need the staging app to link to
//! export MERON_SIGNAL_STAGING=1
//! cargo run --example chat -- /tmp/meron-chat
//! ```
//!
//! The directory holds the accounts and, next to them, the key to their
//! databases. Delete it when done, after `signout`.

use anyhow::{Context, Result, bail};
use meron_core::chat::accounts::Accounts;
use meron_core::chat::service::{BuiltIn, Services};
use meron_core::chat::{
    AccountRuntime, AuthInput, AuthStep, ChatAdapter, ChatStore, Command, Content, RemoteRef,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, BufReader, Lines, Stdin};

const HELP: &str = "\
add SERVICE        sign in to another account: telegram, signal or matrix
accounts           list accounts; `use N` switches
chats              list conversations; `open N` shows one
more               fetch older messages in the open one
send TEXT          write in the open one; `reply ID TEXT` answers a message
edit ID TEXT, del ID, react ID EMOJI, read
search WORDS       in this account
out                what is still to be sent
signout            end this session and remove the account
quit               or kill -9, to see it pick up again";

struct Account {
    id: String,
    store: Arc<ChatStore>,
    adapter: Arc<dyn ChatAdapter>,
    runtime: AccountRuntime,
}

struct Client {
    accounts: Accounts,
    running: Vec<Account>,
    current: usize,
    conversation: Option<(i64, String)>,
    input: Lines<BufReader<Stdin>>,
}

fn now() -> i64 {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH);
    elapsed.map_or(0, |elapsed| elapsed.as_millis() as i64)
}

/// The key to the databases, made on first use.
fn key(dir: &std::path::Path) -> Result<String> {
    use std::io::Write;
    let path = dir.join("key");
    if let Ok(key) = std::fs::read_to_string(&path) {
        return Ok(key);
    }
    let key = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&path)?.write_all(key.as_bytes())?;
    Ok(key)
}

#[tokio::main]
async fn main() -> Result<()> {
    let dir: PathBuf = std::env::args_os()
        .nth(1)
        .context("usage: cargo run --example chat -- <directory>")?
        .into();
    std::fs::create_dir_all(&dir)?;
    let mut client = Client {
        accounts: Accounts::open(dir.join("chat"), key(&dir)?)?,
        running: Vec::new(),
        current: 0,
        conversation: None,
        input: BufReader::new(tokio::io::stdin()).lines(),
    };
    for id in client.accounts.list()? {
        let (service, store) = client.accounts.open_account(&id)?;
        match BuiltIn.adapter(&service, &store) {
            Ok((adapter, true)) => client.start(id, store, adapter).await?,
            Ok(_) => println!("! {id} isn't signed in"),
            Err(err) => println!("! {id}: {err:#}"),
        }
    }
    println!("{HELP}");
    while let Some(line) = client.input.next_line().await? {
        let (command, rest) = line.split_once(' ').unwrap_or((&line, ""));
        if command == "quit" {
            break;
        }
        if let Err(err) = client.run(command, rest.trim()).await {
            println!("! {err:#}");
        }
    }
    for account in client.running {
        account.runtime.stop().await?;
    }
    Ok(())
}

impl Client {
    async fn start(
        &mut self,
        id: String,
        store: Arc<ChatStore>,
        adapter: Arc<dyn ChatAdapter>,
    ) -> Result<()> {
        let runtime = AccountRuntime::start(store.clone(), adapter.clone()).await?;
        self.running.push(Account {
            id,
            store,
            adapter,
            runtime,
        });
        self.current = self.running.len() - 1;
        self.conversation = None;
        Ok(())
    }

    fn account(&self) -> Result<&Account> {
        self.running.get(self.current).context("`add` an account")
    }

    fn open(&self) -> Result<(i64, &str)> {
        let (id, name) = self
            .conversation
            .as_ref()
            .context("`open` a conversation")?;
        Ok((*id, name))
    }

    async fn run(&mut self, command: &str, rest: &str) -> Result<()> {
        match command {
            "" => {}
            "add" => self.add(rest).await?,
            "accounts" => {
                for (i, account) in self.running.iter().enumerate() {
                    let mark = if i == self.current { '*' } else { ' ' };
                    println!("{mark}{i} {} {}", account.adapter.service(), account.id);
                }
            }
            "use" => {
                let index = rest.parse()?;
                self.running.get(index).context("no such account")?;
                self.current = index;
                self.conversation = None;
            }
            "chats" => {
                let store = &self.account()?.store;
                for (i, chat) in store.conversations(false)?.iter().enumerate() {
                    println!("{i:4} {} ({} unread)", chat.title, chat.unread);
                }
            }
            "open" => {
                let chats = self.account()?.store.conversations(false)?;
                let chat = chats.get(rest.parse::<usize>()?).context("no such chat")?;
                self.conversation = Some((chat.id, chat.remote_id.clone()));
                self.show()?;
            }
            "more" => {
                let (id, name) = self.open()?;
                let account = self.account()?;
                match account.store.gaps(id)?.pop() {
                    Some((_, before)) => {
                        let before = (before < i64::MAX).then_some(before);
                        account.runtime.load_history(name, before, 50).await?;
                    }
                    None => println!("that is all there is"),
                }
                self.show()?;
            }
            "send" => self.send(rest, None)?,
            "reply" => {
                let (target, text) = self.target(rest)?;
                self.send(text, Some(target))?;
            }
            "edit" => {
                let (target, text) = self.target(rest)?;
                self.enqueue(|conversation| Command::Edit {
                    conversation,
                    target,
                    content: Content::text(text),
                })?;
            }
            "del" => {
                let (target, _) = self.target(rest)?;
                self.enqueue(|conversation| Command::Delete {
                    conversation,
                    targets: vec![target],
                    for_everyone: true,
                })?;
            }
            "react" => {
                let (target, emoji) = self.target(rest)?;
                self.enqueue(|conversation| Command::React {
                    conversation,
                    target,
                    key: emoji.into(),
                    added: true,
                })?;
            }
            "read" => {
                let (id, _) = self.open()?;
                let newest = self.account()?.store.timeline(id, None, 1)?;
                let position = newest.first().context("nothing to read")?.position;
                self.enqueue(|conversation| Command::MarkRead {
                    conversation,
                    position,
                })?;
            }
            "search" => {
                for found in self.account()?.store.search(rest, None, 20)? {
                    println!(
                        "{} / {}: {}",
                        found.conversation_title, found.sender_name, found.text
                    );
                }
            }
            "out" => {
                for entry in self.account()?.store.outbox()? {
                    println!("{:?} {:?} {}", entry.state, entry.command, entry.error);
                }
            }
            "signout" => {
                self.account()?.adapter.sign_out().await?;
                let account = self.running.remove(self.current);
                self.current = 0;
                self.conversation = None;
                account.runtime.stop().await?;
                drop((account.store, account.adapter));
                self.accounts.remove(&account.id)?;
            }
            _ => println!("{HELP}"),
        }
        Ok(())
    }

    /// The message whose id starts `rest`, and what follows it.
    fn target<'a>(&self, rest: &'a str) -> Result<(RemoteRef, &'a str)> {
        let (id, text) = rest.split_once(' ').unwrap_or((rest, ""));
        let id: i64 = id.parse().context("which message?")?;
        let (conversation, _) = self.open()?;
        let messages = self.account()?.store.timeline(conversation, None, 200)?;
        let message = messages.into_iter().find(|message| message.id == id);
        let target = message.and_then(|message| message.refs.into_iter().next());
        Ok((target.context("no such message")?, text))
    }

    fn enqueue(&self, command: impl FnOnce(String) -> Command) -> Result<()> {
        let (_, conversation) = self.open()?;
        let store = &self.account()?.store;
        store.enqueue(command(conversation.into()), now())?;
        Ok(())
    }

    fn send(&self, text: &str, reply_to: Option<RemoteRef>) -> Result<()> {
        self.enqueue(|conversation| Command::Send {
            conversation,
            content: Content::text(text),
            reply_to,
            thread: None,
        })
    }

    fn show(&self) -> Result<()> {
        let (id, _) = self.open()?;
        let mut messages = self.account()?.store.timeline(id, None, 200)?;
        messages.reverse();
        for message in messages {
            let content = &message.content;
            let kind = match (&content.notice, &content.unsupported, content.media.first()) {
                (Some(notice), ..) => format!("[{}] ", notice.kind),
                (_, Some(kind), _) => format!("[{kind}] "),
                (.., Some(media)) => format!("[{:?}] ", media.kind),
                _ => String::new(),
            };
            println!(
                "{:6} {}: {kind}{} {:?}",
                message.id, message.sender_name, content.text, message.state
            );
        }
        println!("missing: {:?}", self.account()?.store.gaps(id)?);
        Ok(())
    }

    async fn ask(&mut self, question: &str) -> Result<String> {
        println!("{question} (empty to give up)");
        let answer = self.input.next_line().await?.unwrap_or_default();
        if answer.trim().is_empty() {
            bail!("gave up");
        }
        Ok(answer.trim().to_string())
    }

    async fn add(&mut self, service: &str) -> Result<()> {
        let (id, store) = self.accounts.create(service)?;
        let signed_in = match BuiltIn.adapter(service, &store) {
            Ok((adapter, _)) => self.sign_in(&*adapter).await.map(|name| (adapter, name)),
            Err(err) => Err(err),
        };
        match signed_in {
            Ok((adapter, name)) => {
                println!("hello, {name}");
                self.start(id, store, adapter).await
            }
            Err(err) => {
                drop(store);
                self.accounts.remove(&id)?;
                Err(err)
            }
        }
    }

    async fn sign_in(&mut self, adapter: &dyn ChatAdapter) -> Result<String> {
        let mut step = adapter.authenticate(AuthInput::Start).await?;
        let mut shown = String::new();
        loop {
            let input = match step {
                AuthStep::Done { name, .. } => return Ok(name),
                AuthStep::Phone => match self.ask("phone number, or `qr`").await?.as_str() {
                    "qr" => AuthInput::Qr,
                    phone => AuthInput::Phone(phone.into()),
                },
                AuthStep::Code { hint } if hint == "recovery" => {
                    println!("recovery key (empty to go on without)");
                    AuthInput::Code(self.input.next_line().await?.unwrap_or_default())
                }
                AuthStep::Code { hint } => {
                    AuthInput::Code(self.ask(&format!("code sent by {hint}")).await?)
                }
                AuthStep::Password { hint, .. } => {
                    AuthInput::Password(self.ask(&format!("password, hint: {hint}")).await?)
                }
                AuthStep::Qr { payload, .. } => {
                    if payload != shown {
                        println!("scan this as a QR code, or press enter to give up:\n{payload}");
                        shown = payload;
                    }
                    tokio::select! {
                        _ = self.input.next_line() => bail!("gave up"),
                        () = tokio::time::sleep(Duration::from_secs(1)) => AuthInput::Poll,
                    }
                }
                AuthStep::Server => {
                    AuthInput::Server(self.ask("homeserver, or full Matrix ID").await?)
                }
                AuthStep::Username { .. } => AuthInput::Username(self.ask("username").await?),
                AuthStep::Browser { url } => {
                    if url != shown {
                        println!("sign in here, or paste the address it ends at:\n{url}");
                        shown = url;
                    }
                    tokio::select! {
                        line = self.input.next_line() => match line? {
                            Some(address) => AuthInput::Callback(address),
                            None => bail!("gave up"),
                        },
                        () = tokio::time::sleep(Duration::from_secs(1)) => AuthInput::Poll,
                    }
                }
            };
            step = adapter.authenticate(input).await?;
        }
    }
}
