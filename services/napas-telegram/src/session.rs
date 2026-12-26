use std::{
    fs::{File, OpenOptions, TryLockError},
    ops::ControlFlow,
    path::Path,
    sync::Arc,
    time::Duration,
};

use grammers_client::{
    Client, InvocationError, SignInError,
    client::{LoginToken, PasswordToken},
    peer::User,
    tl,
};
use grammers_mtsender::{
    AutoSleep, ConnectionParams, RetryContext, RetryPolicy, SenderPool, UpdatesConfiguration,
};
use grammers_session::{
    Session,
    types::{PeerInfo, UpdateState, UpdatesState},
    updates::UpdatesLike,
};
use tokio::{
    sync::{broadcast, mpsc},
    task::JoinHandle,
};

use crate::{
    Result, TelegramClient, TelegramConfig, TelegramError, TelegramEvent, file_session::FileSession,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoginState {
    PhoneRequired,
    CodeRequired,
    PasswordRequired { hint: Option<String> },
    Authorized,
}

/// A QR sign-in link and the Unix time when Telegram stops accepting it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrLogin {
    pub url: String,
    pub expires: i64,
}

/// Requests the user waits for while the worker handles nothing else.
const INTERACTIVE: [u32; 7] = {
    use tl::{Identifiable, functions::*};
    [
        messages::SendMessage::CONSTRUCTOR_ID,
        messages::EditMessage::CONSTRUCTOR_ID,
        messages::SendReaction::CONSTRUCTOR_ID,
        messages::ForwardMessages::CONSTRUCTOR_ID,
        messages::DeleteMessages::CONSTRUCTOR_ID,
        channels::DeleteMessages::CONSTRUCTOR_ID,
        messages::UpdatePinnedMessage::CONSTRUCTOR_ID,
    ]
};

/// Reports a flood or slow mode wait over 3 s for interactive requests at once. Updates, history
/// and file transfers share this policy and keep the default sleep of up to 60 s.
struct Retry;

impl RetryPolicy for Retry {
    fn should_retry(&self, ctx: &RetryContext) -> ControlFlow<(), Duration> {
        let mut policy = AutoSleep::default();
        if let InvocationError::Rpc(error) = &ctx.error
            && error.caused_by.is_some_and(|id| INTERACTIVE.contains(&id))
        {
            policy.threshold = Duration::from_secs(3);
        }
        policy.should_retry(ctx)
    }
}

/// Caches the account's own peer, as grammers does on sign-in.
async fn remember_self(session: &FileSession, user: &User) -> Result<()> {
    let auth = user
        .to_ref()
        .await
        .map_err(TelegramError::SessionStorage)?
        .ok_or(TelegramError::UnknownPeer)?
        .auth;
    session
        .cache_peer(PeerInfo::User {
            id: user.id().bare_id_unchecked(),
            auth: Some(auth),
            bot: Some(user.is_bot()),
            is_self: Some(true),
        })
        .await?;
    Ok(())
}

/// `tg://login?token=<base64url>`, unpadded like TDLib's `base64url_encode`.
pub fn qr_url(token: &[u8]) -> String {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    format!("tg://login?token={}", URL_SAFE_NO_PAD.encode(token))
}

/// Seconds until a QR token should be exported again (`expires` minus now, as Telegram Desktop).
/// shortcut: the local clock stands in for server time, so a token that looks already expired
/// or valid for over 2 min means clock skew and refreshes in 30 s; use MTProto server time if
/// skewed clocks become a real problem.
pub fn qr_refresh_in(expires: i64, now: i64) -> u64 {
    match expires - now {
        left @ 1..=120 => left as u64,
        _ => 30,
    }
}

enum Login {
    Phone,
    Code(LoginToken),
    Password {
        hint: Option<String>,
        token: Option<PasswordToken>,
    },
    Authorized(Box<User>),
}

/// Opens a single Telegram account in a profile and manages its sign-in steps.
pub struct TelegramSession {
    connection: Connection,
    session: Arc<FileSession>,
    updates: mpsc::Receiver<UpdatesLike>,
    api_hash: Option<String>,
    login: Login,
}

impl TelegramSession {
    pub async fn from_env(profile_dir: impl AsRef<Path>) -> Result<Self> {
        Self::with_config(profile_dir, TelegramConfig::from_env()?, None).await
    }

    pub async fn connect(
        profile_dir: impl AsRef<Path>,
        api_id: i32,
        api_hash: impl Into<String>,
    ) -> Result<Self> {
        Self::with_config(profile_dir, TelegramConfig::new(api_id, api_hash)?, None).await
    }

    /// `proxy` (`socks5://…`) carries every connection, media DCs included; without it
    /// nothing connects, there is no direct fallback.
    pub async fn with_config(
        profile_dir: impl AsRef<Path>,
        config: TelegramConfig,
        proxy: Option<&str>,
    ) -> Result<Self> {
        Self::open(profile_dir.as_ref(), Some(config), proxy).await
    }

    /// Opens a saved session using its public application ID. A fresh login needs an API hash.
    pub async fn resume(profile_dir: impl AsRef<Path>, proxy: Option<&str>) -> Result<Self> {
        Self::open(profile_dir.as_ref(), None, proxy).await
    }

    pub async fn close(self) -> Result<()> {
        self.connection.shutdown().await
    }

    /// Removes the saved authorization file once the profile is disconnected.
    pub fn forget(profile_dir: impl AsRef<Path>) -> Result<()> {
        let dir = profile_dir.as_ref();
        let _lock = lock_profile(dir)?;
        match std::fs::remove_file(dir.join("telegram.session")) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    async fn open(profile_dir: &Path, config: Option<TelegramConfig>, proxy: Option<&str>) -> Result<Self> {
        std::fs::create_dir_all(profile_dir)?;
        let profile_lock = lock_profile(profile_dir)?;
        let session = Arc::new(
            FileSession::open(profile_dir.join("telegram.session"))
                .map_err(TelegramError::OpenSession)?,
        );
        let (api_id, api_hash) = if let Some(config) = config {
            session.bind_api_id(config.api_id)?;
            (config.api_id, Some(config.api_hash))
        } else {
            (
                session
                    .api_id()?
                    .ok_or(TelegramError::MissingConfig("NAPAS_TG_API_ID"))?,
                None,
            )
        };
        let SenderPool {
            runner,
            handle,
            updates,
        } = SenderPool::with_configuration(
            Arc::clone(&session),
            api_id,
            ConnectionParams {
                proxy_url: proxy.map(str::to_owned),
                retry_policy: Box::new(Retry),
                ..Default::default()
            },
        );
        let connection = Connection {
            client: Client::new(handle),
            task: tokio::spawn(async move {
                let _profile_lock = profile_lock;
                runner.run().await;
            }),
        };
        let login = match connection.client.get_me().await {
            Ok(account) => {
                // Sessions saved before this lack the own peer that «Избранное» needs.
                // A failure here must not stop a signed-in account from opening.
                let _ = remember_self(&session, &account).await;
                Login::Authorized(Box::new(account))
            }
            Err(InvocationError::Rpc(error)) if error.code == 401 => {
                session
                    .clear_account()
                    .map_err(|error| TelegramError::SessionStorage(Box::new(error)))?;
                Login::Phone
            }
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            connection,
            session,
            updates,
            api_hash,
            login,
        })
    }

    pub fn login_state(&self) -> LoginState {
        match &self.login {
            Login::Phone => LoginState::PhoneRequired,
            Login::Code(_) => LoginState::CodeRequired,
            Login::Password { hint, .. } => LoginState::PasswordRequired { hint: hint.clone() },
            Login::Authorized(_) => LoginState::Authorized,
        }
    }

    /// Requests a new code for an international phone number. Can also restart a pending login.
    pub async fn request_code(&mut self, phone: &str) -> Result<()> {
        if matches!(self.login, Login::Authorized(_)) {
            return Err(TelegramError::LoginStep);
        }
        let token = self
            .connection
            .client
            .request_login_code(
                phone.trim(),
                self.api_hash
                    .as_deref()
                    .ok_or(TelegramError::MissingConfig("NAPAS_TG_API_HASH"))?,
            )
            .await?;
        self.login = Login::Code(token);
        Ok(())
    }

    pub async fn submit_code(&mut self, code: &str) -> Result<LoginState> {
        let Login::Code(token) = &self.login else {
            return Err(TelegramError::LoginStep);
        };
        match self.connection.client.sign_in(token, code.trim()).await {
            Ok(account) => self.login = Login::Authorized(Box::new(account)),
            Err(SignInError::PasswordRequired(token)) => {
                self.login = Login::Password {
                    hint: token.hint().map(str::to_owned),
                    token: Some(token),
                };
            }
            Err(error) => return Err(error.into()),
        }
        Ok(self.login_state())
    }

    pub async fn submit_password(&mut self, password: &str) -> Result<()> {
        let Login::Password { token, .. } = &mut self.login else {
            return Err(TelegramError::LoginStep);
        };
        let client = &self.connection.client;
        // Telegram can invalidate the SRP challenge before submission. Like
        // Telegram Desktop, refresh it once, without retrying wrong passwords.
        let mut refreshed = false;
        loop {
            let challenge = match token.take() {
                Some(token) => token,
                None => PasswordToken::new(
                    client
                        .invoke(&tl::functions::account::GetPassword {})
                        .await?
                        .into(),
                ),
            };
            match client.check_password(challenge, password).await {
                Ok(account) => {
                    self.login = Login::Authorized(Box::new(account));
                    return Ok(());
                }
                Err(SignInError::InvalidPassword(_)) => return Err(TelegramError::InvalidPassword),
                Err(SignInError::Other(error)) if !refreshed && error.is("SRP_ID_INVALID") => {
                    refreshed = true;
                }
                Err(error) => return Err(error.into()),
            }
        }
    }

    /// Exports a QR sign-in token (`auth.exportLoginToken`). After a scan, call it again: `None`
    /// means the login moved on (`Authorized` or `PasswordRequired`, see `login_state`).
    pub async fn qr_login(&mut self) -> Result<Option<QrLogin>> {
        if matches!(self.login, Login::Authorized(_)) {
            return Err(TelegramError::LoginStep);
        }
        let request = tl::functions::auth::ExportLoginToken {
            api_id: self
                .session
                .api_id()?
                .ok_or(TelegramError::MissingConfig("NAPAS_TG_API_ID"))?,
            api_hash: self
                .api_hash
                .clone()
                .ok_or(TelegramError::MissingConfig("NAPAS_TG_API_HASH"))?,
            except_ids: Vec::new(),
        };
        let client = &self.connection.client;
        let mut result = client.invoke(&request).await;
        let mut migrated = false;
        loop {
            use tl::enums::auth::LoginToken as Token;
            match result {
                Ok(Token::Token(token)) => {
                    return Ok(Some(QrLogin {
                        url: qr_url(&token.token),
                        expires: token.expires.into(),
                    }));
                }
                // The account lives in another DC: make it home and import the token there.
                Ok(Token::MigrateTo(migrate)) if !migrated => {
                    migrated = true;
                    self.session.set_home_dc_id(migrate.dc_id).await?;
                    result = client
                        .invoke(&tl::functions::auth::ImportLoginToken { token: migrate.token })
                        .await;
                }
                Ok(Token::MigrateTo(_)) => return Err(TelegramError::LoginStep),
                Ok(Token::Success(success)) => {
                    let tl::enums::auth::Authorization::Authorization(authorization) =
                        success.authorization
                    else {
                        return Err(SignInError::SignUpRequired.into());
                    };
                    let account = self.complete_qr_login(authorization).await?;
                    self.login = Login::Authorized(Box::new(account));
                    return Ok(None);
                }
                Err(error) if error.is("SESSION_PASSWORD_NEEDED") => {
                    let token = PasswordToken::new(
                        client
                            .invoke(&tl::functions::account::GetPassword {})
                            .await?
                            .into(),
                    );
                    self.login = Login::Password {
                        hint: token.hint().map(str::to_owned),
                        token: Some(token),
                    };
                    return Ok(None);
                }
                Err(error) => return Err(error.into()),
            }
        }
    }

    /// Resolves when Telegram reports a scanned QR token (`updateLoginToken`). Updates received
    /// before sign-in carry nothing else worth keeping; the session state comes from `GetState`.
    pub async fn qr_scanned(&mut self) {
        while let Some(updates) = self.updates.recv().await {
            if let UpdatesLike::Updates(updates) = &updates
                && has_login_token(updates)
            {
                return;
            }
        }
        std::future::pending().await
    }

    /// grammers' private `complete_login`: remembers the signed-in user and the update state.
    async fn complete_qr_login(
        &self,
        authorization: tl::types::auth::Authorization,
    ) -> Result<User> {
        let client = &self.connection.client;
        let state = client.invoke(&tl::functions::updates::GetState {}).await.ok();
        let user = User::from_raw(client, authorization.user);
        remember_self(&self.session, &user).await?;
        if let Some(tl::enums::updates::State::State(state)) = state {
            self.session
                .set_update_state(UpdateState::All(UpdatesState {
                    pts: state.pts,
                    qts: state.qts,
                    date: state.date,
                    seq: state.seq,
                    channels: Vec::new(),
                }))
                .await?;
        }
        Ok(user)
    }

    /// Starts background updates after sign-in and returns the first event receiver.
    pub async fn start(self) -> Result<(TelegramClient, broadcast::Receiver<TelegramEvent>)> {
        let Login::Authorized(account) = self.login else {
            return Err(TelegramError::LoginStep);
        };
        let updates = self
            .connection
            .client
            .stream_updates(self.updates, UpdatesConfiguration { catch_up: true })
            .await
            .map_err(TelegramError::SessionStorage)?;
        Ok(TelegramClient::start(
            self.connection,
            self.session,
            *account,
            updates,
        ))
    }
}

pub(crate) struct Connection {
    pub(crate) client: Client,
    task: JoinHandle<()>,
}

impl Connection {
    pub(crate) async fn shutdown(mut self) -> Result<()> {
        self.client.disconnect();
        stop_runner(&mut self.task, Duration::from_secs(5)).await
    }
}

async fn stop_runner(task: &mut JoinHandle<()>, timeout: Duration) -> Result<()> {
    match tokio::time::timeout(timeout, &mut *task).await {
        Ok(result) => Ok(result?),
        Err(_) => {
            task.abort();
            let _ = task.await;
            Err(TelegramError::ShutdownTimeout)
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.client.disconnect();
        self.task.abort();
    }
}

fn lock_profile(dir: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("telegram.session.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(TelegramError::ProfileInUse),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

fn has_login_token(updates: &tl::enums::Updates) -> bool {
    use tl::enums::{Update, Updates};
    match updates {
        Updates::UpdateShort(short) => matches!(short.update, Update::LoginToken),
        Updates::Updates(all) => all.updates.iter().any(|u| matches!(u, Update::LoginToken)),
        Updates::Combined(all) => all.updates.iter().any(|u| matches!(u, Update::LoginToken)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use grammers_session::{Session, types::PeerId};

    #[test]
    fn only_interactive_requests_report_long_waits_at_once() {
        use grammers_client::tl::{Identifiable, functions};
        let wait = |request: u32, seconds: u32| {
            super::RetryPolicy::should_retry(
                &super::Retry,
                &super::RetryContext {
                    fail_count: std::num::NonZeroU32::MIN,
                    slept_so_far: super::Duration::ZERO,
                    error: super::InvocationError::Rpc(grammers_mtsender::RpcError {
                        code: 420,
                        name: "SLOWMODE_WAIT".into(),
                        value: Some(seconds),
                        caused_by: Some(request),
                    }),
                },
            )
            .is_continue()
        };
        let send = functions::messages::SendMessage::CONSTRUCTOR_ID;
        assert!(wait(send, 3) && !wait(send, 4));
        assert!(wait(functions::upload::SaveFilePart::CONSTRUCTOR_ID, 60));
        assert!(wait(functions::updates::GetDifference::CONSTRUCTOR_ID, 60));
    }

    use super::*;

    #[test]
    fn qr_token_becomes_unpadded_base64url_link() {
        assert_eq!(qr_url(&[0xfb, 0xff, 0x01]), "tg://login?token=-_8B");
        assert_eq!(qr_url(&[0xff; 4]), "tg://login?token=_____w");
    }

    #[test]
    fn qr_token_refreshes_at_expiry_or_after_clock_skew() {
        assert_eq!(qr_refresh_in(1_030, 1_000), 30);
        assert_eq!(qr_refresh_in(1_001, 1_000), 1);
        // Already expired or valid for hours: the local clock is off, poll at a sane pace.
        assert_eq!(qr_refresh_in(1_000, 1_000), 30);
        assert_eq!(qr_refresh_in(900, 1_000), 30);
        assert_eq!(qr_refresh_in(10_000, 1_000), 30);
    }

    #[test]
    fn profile_has_one_session_owner() {
        let profile = tempfile::tempdir().unwrap();
        let lock = lock_profile(profile.path()).unwrap();
        assert!(matches!(
            lock_profile(profile.path()),
            Err(TelegramError::ProfileInUse)
        ));
        drop(lock);
        assert!(lock_profile(profile.path()).is_ok());
    }

    #[tokio::test]
    async fn stalled_runner_releases_profile_before_reconnect() {
        let profile = tempfile::tempdir().unwrap();
        let lock = lock_profile(profile.path()).unwrap();
        let mut runner = tokio::spawn(async move {
            let _lock = lock;
            std::future::pending::<()>().await;
        });
        assert!(matches!(
            stop_runner(&mut runner, Duration::ZERO).await,
            Err(TelegramError::ShutdownTimeout)
        ));
        assert!(lock_profile(profile.path()).is_ok());
    }

    #[tokio::test]
    async fn session_retains_authorization_data_on_reopen() {
        let profile = tempfile::tempdir().unwrap();
        let path = profile.path().join("telegram.session");
        let session = FileSession::open(path.clone()).unwrap();
        session.bind_api_id(12345).unwrap();
        let mut dc = session
            .dc_option(session.home_dc_id().unwrap())
            .unwrap()
            .unwrap();
        dc.auth_key = Some([7; 256]);
        session.set_dc_option(&dc).await.unwrap();
        session
            .cache_peer(grammers_session::types::PeerInfo::User {
                id: 42,
                auth: Some(grammers_session::types::PeerAuth::from_hash(123)),
                bot: Some(false),
                is_self: Some(true),
            })
            .await
            .unwrap();
        drop(session);

        let reopened = FileSession::open(path.clone()).unwrap();
        assert_eq!(reopened.api_id().unwrap(), Some(12345));
        assert_eq!(
            reopened.dc_option(dc.id).unwrap().unwrap().auth_key,
            dc.auth_key
        );
        assert!(reopened.peer(PeerId::self_user()).await.unwrap().is_some());
        drop(reopened);
        TelegramSession::forget(profile.path()).unwrap();
        assert!(!path.exists());
    }
}
