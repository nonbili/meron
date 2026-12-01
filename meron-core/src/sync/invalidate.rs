use std::sync::Arc;

use anyhow::Result;

use super::{Applied, Choices, Kind, Replica, Store};
use crate::{
    engine::{Engine, creds_have_required_secret},
    store,
};

pub type AppliedCallback = Arc<dyn Fn(&Applied) + Send + Sync>;

impl Engine {
    #[cfg(test)]
    pub async fn sync_device(
        &self,
        replica: &mut Replica,
        store: &mut impl Store,
        choices: &Choices,
        now_ms: u64,
    ) -> Result<Applied> {
        self.sync_device_pass(
            replica,
            store,
            choices,
            now_ms,
            super::replica::ExchangeOptions {
                can_push: true,
                ..Default::default()
            },
        )
        .await
    }

    /// Refresh runtime caches even if a push or a keychain retry failed after
    /// the database commit.
    pub(super) async fn sync_device_pass(
        &self,
        replica: &mut Replica,
        store: &mut impl Store,
        choices: &Choices,
        now_ms: u64,
        options: super::replica::ExchangeOptions,
    ) -> Result<Applied> {
        let result = replica.sync_pass(
            &self.db,
            self.host.as_ref(),
            store,
            choices,
            now_ms,
            options,
        );
        let applied = match &result {
            Ok(applied) => applied.clone(),
            Err(_) => replica.take_applied(),
        };
        if let Err(error) = self.invalidate_after_sync(&applied).await {
            replica.retain_applied(applied);
            result?;
            return Err(error);
        }
        result
    }

    pub async fn invalidate_after_sync(&self, changed: &Applied) -> Result<()> {
        if changed.is_empty() {
            return Ok(());
        }
        let mut keychain = std::collections::BTreeMap::new();
        if self.host.uses_keychain() {
            let mail = {
                let conn = self.db.lock().unwrap();
                let mut mail = Vec::new();
                for id in &changed.accounts {
                    if store::load_account(&conn, id)?.is_some() {
                        mail.push(id);
                    }
                }
                mail
            };
            for id in mail {
                let secret = self.host.load_keychain_secret(id).unwrap_or_else(|err| {
                    eprintln!("meron-core: could not load keychain secret for {id}: {err:#}");
                    Default::default()
                });
                keychain.insert(id, secret);
            }
        }
        {
            let mut accounts = self.accounts.lock().await;
            let conn = self.db.lock().unwrap();
            for id in &changed.accounts {
                let creds = store::load_account(&conn, id)?.and_then(|mut creds| {
                    if let Some(secret) = keychain.get(id) {
                        secret.apply_to(&mut creds);
                    } else if !self.host.uses_keychain() {
                        self.host.apply_secret(&conn, id, &mut creds);
                    }
                    creds_have_required_secret(&creds).then_some(creds)
                });
                if let Some(creds) = creds {
                    accounts.insert(id.clone(), creds);
                } else {
                    accounts.remove(id);
                }
                self.clear_pool(id);
            }
            if changed.proxy {
                crate::proxy::load_global(&conn)?;
                self.clear_all_pools();
            }
            if changed.kinds.iter().any(|kind| {
                matches!(
                    kind,
                    Kind::PgpPeer
                        | Kind::PgpVerified
                        | Kind::PgpAccount
                        | Kind::PgpOwn
                        | Kind::Account
                )
            }) {
                crate::openpgp::store::reload(&conn)?;
            }
        }
        {
            let mut cache = self.carddav_secrets.lock().unwrap();
            for id in &changed.carddav_accounts {
                cache.remove(id);
            }
        }
        {
            let mut cache = self.dav_credentials.lock().unwrap();
            for id in &changed.dav_accounts {
                cache.remove(id);
            }
        }
        if !changed.accounts.is_empty() || changed.proxy {
            self.pause_signal.notify_waiters();
            self.resume_signal.notify_waiters();
        }
        if let Some(notify) = self.sync_applied.get() {
            notify(changed);
        }
        Ok(())
    }
}
