use std::{
    fs::{File, OpenOptions, TryLockError},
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
use grammers_mtsender::{ConnectionParams, SenderPool, UpdatesConfiguration};
use grammers_session::updates::UpdatesLike;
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
                    .ok_or(TelegramError::MissingConfig("PRISM_TG_API_ID"))?,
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
            ConnectionParams { proxy_url: proxy.map(str::to_owned), ..Default::default() },
        );
        let connection = Connection {
            client: Client::new(handle),
            task: tokio::spawn(async move {
                let _profile_lock = profile_lock;
                runner.run().await;
            }),
        };
        let login = match connection.client.get_me().await {
            Ok(account) => Login::Authorized(Box::new(account)),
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
                    .ok_or(TelegramError::MissingConfig("PRISM_TG_API_HASH"))?,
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

#[cfg(test)]
mod tests {
    use grammers_session::{Session, types::PeerId};

    use super::*;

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
