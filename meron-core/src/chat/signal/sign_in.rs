//! Signing in: Meron becomes another device of an account, which its phone
//! allows by scanning a code. Signal has no other way in but to take the
//! account over from the phone.

use anyhow::{Context, Result, bail};
use futures::StreamExt;
use futures::channel::mpsc;
use tokio::task::JoinHandle;

use super::Shared;
use super::convert::direct;
use super::keys::{Identity, Keys};
use crate::chat::adapter::{AuthInput, AuthStep};
use crate::chat::runtime::now_ms;

/// Roughly how long a code is good for. The server decides: when it hangs up,
/// the next poll brings another code.
const CODE_LASTS: i64 = 90_000;

pub(super) struct Linking {
    code: String,
    expires_at: i64,
    task: JoinHandle<Result<()>>,
}

impl Drop for Linking {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Shared {
    pub(super) async fn sign_in(&self, input: AuthInput) -> Result<AuthStep> {
        let mut linking = self.linking.lock().await;
        match input {
            AuthInput::Start | AuthInput::Qr => *linking = Some(self.start_linking().await?),
            AuthInput::Poll => {
                let Some(current) = &mut *linking else {
                    bail!("signing in hasn't started");
                };
                if current.task.is_finished() {
                    let result = (&mut current.task).await?;
                    *linking = None;
                    if let Err(err) = result {
                        // Most often nobody scanned the code in time.
                        crate::mlog!(crate::log::Level::Warn, "chat", "signal: linking: {err:#}");
                        *linking = Some(self.start_linking().await?);
                    }
                }
            }
            _ => bail!("Signal didn't ask for that"),
        }
        Ok(match &*linking {
            Some(current) => AuthStep::Qr {
                payload: current.code.clone(),
                expires_at: current.expires_at,
            },
            None => {
                let account = self.account()?;
                AuthStep::Done {
                    remote_id: account.me(),
                    name: account.phone,
                }
            }
        })
    }

    async fn start_linking(&self) -> Result<Linking> {
        if self.is_signed_in()? {
            bail!("the account is already signed in");
        }
        let (sender, mut code) = mpsc::channel(1);
        // Not all of `self`, which holds the task: neither would ever end.
        let (store, network) = (self.store.clone(), self.network.clone());
        let task = tokio::spawn(async move {
            // Held back, so that a try that fails leaves nothing behind.
            let aci = Keys::pending(store.clone(), Identity::Aci, None);
            let pni = Keys::pending(store.clone(), Identity::Pni, None);
            let account = network.link(aci.clone(), pni.clone(), sender).await?;
            let mut writes = aci.take();
            writes.extend(pni.take());
            writes.push(account.write()?);
            tokio::task::spawn_blocking(move || {
                store.write_private(&writes)?;
                // The conversation with oneself exists from the start.
                let generation = store.begin_run()?;
                store.commit(
                    generation,
                    crate::chat::adapter::ChangeBatch::new(vec![
                        crate::chat::Change::Actor(crate::chat::ActorPatch {
                            is_self: Some(true),
                            ..crate::chat::ActorPatch::new(account.me())
                        }),
                        crate::chat::Change::Conversation(direct(&account.me())),
                    ]),
                )
            })
            .await?
        });
        let mut linking = Linking {
            code: String::new(),
            expires_at: now_ms() + CODE_LASTS,
            task,
        };
        match code.next().await {
            Some(code) => linking.code = code,
            // It ended before there was one, and says why.
            None => {
                (&mut linking.task).await??;
                None.context("Signal sent no code to scan")?
            }
        }
        Ok(linking)
    }
}
