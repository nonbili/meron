//! Signing in: by phone number and code, or by scanning a QR code with a phone
//! that is already signed in, then the account's password if it has one.

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use grammers_crypto::two_factor_auth::{calculate_2fa, check_p_and_g};
use grammers_mtsender::InvocationError;
use grammers_tl_types as tl;
use rand::RngCore;
use std::time::Duration;
use tokio::time::Instant;
use zeroize::Zeroize;

use super::TelegramAdapter;
use super::convert::user_key;
use super::rpc::call;
use super::session::set_self_id;
use crate::chat::adapter::{AuthInput, AuthStep};

/// Codes sent there are checked in a way of their own.
const BY_EMAIL: &str = "email";

/// The code that was asked for.
#[derive(Default)]
pub(super) struct Progress {
    phone: String,
    code_hash: String,
    hint: String,
    /// When another may be asked for, if there is another way to send one.
    resend_at: Option<Instant>,
}

impl Progress {
    fn step(&self) -> AuthStep {
        let left = |at: Instant| at.saturating_duration_since(Instant::now());
        AuthStep::Code {
            hint: self.hint.clone(),
            // Rounded up: asked a moment early, Telegram refuses.
            resend_after: self
                .resend_at
                .map(|at| left(at).as_millis().div_ceil(1000) as u32),
        }
    }
}

/// Accounts live on one of several servers, and only that one signs them in.
pub(super) fn other_server(err: &InvocationError) -> Option<i32> {
    match err {
        InvocationError::Rpc(rpc) if rpc.code == 303 => rpc.value?.try_into().ok(),
        _ => None,
    }
}

impl TelegramAdapter {
    pub(super) async fn take_sign_in_step(&self, input: AuthInput) -> Result<AuthStep> {
        match input {
            AuthInput::Start => Ok(AuthStep::Phone),
            AuthInput::Qr | AuthInput::Poll => self.qr_code().await,
            AuthInput::Phone(phone) => self.send_code(phone).await,
            AuthInput::Code(code) => self.check_code(code).await,
            AuthInput::Resend => self.resend_code().await,
            AuthInput::Password(password) => self.check_password(password).await,
            _ => bail!("Telegram didn't ask for that"),
        }
    }

    async fn send_code(&self, phone: String) -> Result<AuthStep> {
        let request = tl::functions::auth::SendCode {
            phone_number: phone.clone(),
            api_id: self.credentials.id,
            api_hash: self.credentials.hash.clone(),
            settings: tl::types::CodeSettings {
                allow_flashcall: false,
                current_number: false,
                allow_app_hash: false,
                allow_missed_call: false,
                allow_firebase: false,
                unknown_number: false,
                logout_tokens: None,
                token: None,
                app_sandbox: None,
            }
            .into(),
        };
        let mut answer = call(&*self.rpc, &request).await;
        if let Some(dc_id) = answer.as_ref().err().and_then(other_server) {
            self.rpc.move_to(dc_id).await?;
            answer = call(&*self.rpc, &request).await;
        }
        match answer {
            Ok(sent) => self.code_sent(phone, sent).await,
            Err(err) if err.is("PHONE_NUMBER_INVALID") => Ok(AuthStep::Phone),
            Err(err) => Err(err.into()),
        }
    }

    /// Another code, in the next of the ways Telegram has.
    async fn resend_code(&self) -> Result<AuthStep> {
        let request = {
            let progress = self.sign_in.lock().await;
            if progress.code_hash.is_empty() {
                bail!("no code was asked for");
            }
            tl::functions::auth::ResendCode {
                phone_number: progress.phone.clone(),
                phone_code_hash: progress.code_hash.clone(),
                reason: None,
            }
        };
        let sent = call(&*self.rpc, &request).await?;
        self.code_sent(request.phone_number, sent).await
    }

    async fn code_sent(&self, phone: String, sent: tl::enums::auth::SentCode) -> Result<AuthStep> {
        let code = match sent {
            tl::enums::auth::SentCode::Code(code) => code,
            tl::enums::auth::SentCode::Success(done) => {
                return self.signed_in(done.authorization);
            }
            tl::enums::auth::SentCode::PaymentRequired(_) => {
                bail!("Telegram wants a payment to sign this number in; use its own app first")
            }
        };
        use tl::enums::auth::SentCodeType;
        let hint = match code.r#type {
            SentCodeType::App(_) => "app",
            SentCodeType::Sms(_) | SentCodeType::SmsWord(_) | SentCodeType::SmsPhrase(_) => "sms",
            SentCodeType::Call(_) => "call",
            SentCodeType::EmailCode(_) => BY_EMAIL,
            SentCodeType::FragmentSms(_) => "fragment",
            SentCodeType::SetUpEmailRequired(_) => {
                bail!("Telegram wants an email address for this account; add one in its own app")
            }
            _ => "other",
        };
        let wait = code.timeout.and_then(|seconds| seconds.try_into().ok());
        let progress = Progress {
            phone,
            code_hash: code.phone_code_hash,
            hint: hint.into(),
            resend_at: code
                .next_type
                .map(|_| Instant::now() + Duration::from_secs(wait.unwrap_or(0))),
        };
        let step = progress.step();
        *self.sign_in.lock().await = progress;
        Ok(step)
    }

    async fn check_code(&self, code: String) -> Result<AuthStep> {
        let (request, again) = {
            let progress = self.sign_in.lock().await;
            if progress.code_hash.is_empty() {
                bail!("no code was asked for");
            }
            let (phone_code, email_verification) = if progress.hint == BY_EMAIL {
                let code = tl::types::EmailVerificationCode { code };
                (None, Some(code.into()))
            } else {
                (Some(code), None)
            };
            let request = tl::functions::auth::SignIn {
                phone_number: progress.phone.clone(),
                phone_code_hash: progress.code_hash.clone(),
                phone_code,
                email_verification,
            };
            (request, progress.step())
        };
        match call(&*self.rpc, &request).await {
            Ok(authorization) => self.signed_in(authorization),
            Err(err) if err.is("SESSION_PASSWORD_NEEDED") => self.password_step().await,
            Err(err) if err.is("*CODE_INVALID") || err.is("*CODE_EMPTY") => Ok(again),
            Err(err) => Err(err.into()),
        }
    }

    async fn password(&self) -> Result<tl::types::account::Password> {
        let password = call(&*self.rpc, &tl::functions::account::GetPassword {}).await?;
        let tl::enums::account::Password::Password(password) = password;
        Ok(password)
    }

    async fn password_step(&self) -> Result<AuthStep> {
        Ok(AuthStep::Password {
            hint: self.password().await?.hint.unwrap_or_default(),
            browser: false,
        })
    }

    /// Proves knowledge of the password without sending it:
    /// <https://core.telegram.org/api/srp>.
    async fn check_password(&self, mut password: String) -> Result<AuthStep> {
        // Each try needs a fresh challenge.
        let challenge = self.password().await?;
        let hint = challenge.hint.clone().unwrap_or_default();
        let (Some(algorithm), Some(srp_b), Some(srp_id)) =
            (challenge.current_algo, challenge.srp_b, challenge.srp_id)
        else {
            bail!("the account has no password");
        };
        use tl::enums::PasswordKdfAlgo as Algorithm;
        let Algorithm::Sha256Sha256Pbkdf2Hmacsha512iter100000Sha256ModPow(algorithm) = algorithm
        else {
            bail!("this Meron is too old to check the account's password");
        };
        let mut secret = vec![0; 256];
        rand::rngs::OsRng.fill_bytes(&mut secret);
        // Slow on purpose.
        let answer = tokio::task::spawn_blocking(move || {
            // `check_p_and_g` panics on any other `g`.
            let safe = (2..=7).contains(&algorithm.g) && check_p_and_g(&algorithm.p, &algorithm.g);
            if !safe {
                password.zeroize();
                return None;
            }
            let answer = calculate_2fa(
                &algorithm.salt1,
                &algorithm.salt2,
                &algorithm.p,
                &algorithm.g,
                srp_b,
                secret,
                &password,
            );
            password.zeroize();
            Some(answer)
        });
        let Some((m1, a)) = answer.await? else {
            bail!("Telegram's password challenge isn't safe to answer");
        };
        let request = tl::functions::auth::CheckPassword {
            password: tl::types::InputCheckPasswordSrp {
                srp_id,
                a: a.to_vec(),
                m1: m1.to_vec(),
            }
            .into(),
        };
        match call(&*self.rpc, &request).await {
            Ok(authorization) => self.signed_in(authorization),
            Err(err) if err.is("PASSWORD_HASH_INVALID") => Ok(AuthStep::Password {
                hint,
                browser: false,
            }),
            Err(err) => Err(err.into()),
        }
    }

    /// A code to scan. Asking again also tells whether it was.
    async fn qr_code(&self) -> Result<AuthStep> {
        use tl::enums::auth::LoginToken;
        let request = tl::functions::auth::ExportLoginToken {
            api_id: self.credentials.id,
            api_hash: self.credentials.hash.clone(),
            except_ids: Vec::new(),
        };
        let mut answer = call(&*self.rpc, &request).await;
        if let Ok(LoginToken::MigrateTo(token)) = answer {
            self.rpc.move_to(token.dc_id).await?;
            let request = tl::functions::auth::ImportLoginToken { token: token.token };
            answer = call(&*self.rpc, &request).await;
        }
        match answer {
            Ok(LoginToken::Token(token)) => Ok(AuthStep::Qr {
                payload: format!(
                    "tg://login?token={}",
                    BASE64_URL_SAFE_NO_PAD.encode(&token.token)
                ),
                expires_at: i64::from(token.expires) * 1000,
            }),
            Ok(LoginToken::Success(done)) => self.signed_in(done.authorization),
            Ok(LoginToken::MigrateTo(_)) => bail!("Telegram keeps moving the account"),
            Err(err) if err.is("SESSION_PASSWORD_NEEDED") => self.password_step().await,
            Err(err) => Err(err.into()),
        }
    }

    fn signed_in(&self, authorization: tl::enums::auth::Authorization) -> Result<AuthStep> {
        let tl::enums::auth::Authorization::Authorization(authorization) = authorization else {
            bail!("no Telegram account has this number; create one in Telegram's own app");
        };
        let tl::enums::User::User(user) = authorization.user else {
            bail!("Telegram didn't say who signed in");
        };
        set_self_id(&self.store, user.id).context("store who signed in")?;
        let name = [user.first_name, user.last_name]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        Ok(AuthStep::Done {
            remote_id: user_key(user.id),
            name,
        })
    }
}
