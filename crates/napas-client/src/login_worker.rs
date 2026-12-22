//! Background sign-in: saved-login lookup, the form's requests and credential storage.
//!
//! Network sign-in needs the `discord-login` feature (it links BoringSSL through
//! `napas-discord/transport`). Without it `start` returns `None` and the UI opens the local
//! preview directly, as before.
#![cfg_attr(not(feature = "discord-login"), allow(dead_code))]

use std::sync::mpsc::SyncSender;

use makepad_widgets::ToUISender;
use napas_discord::auth::{AuthError, AuthRequest, LoginReply};

pub enum LoginCommand {
    /// Look up the saved login and, when found, wait for its READY. Tagged with a generation
    /// so the UI can discard a late answer.
    Restore(u64),
    /// The sign-in page's opening requests.
    Prepare,
    Run(AuthRequest),
    Logout,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    /// `Some(false)`: the credential store refused the token, the login lasts for this session
    /// only. `None`: it did not answer in time and may still save it.
    pub saved: Option<bool>,
}

pub struct ConnectedAccount {
    pub account: Account,
    #[cfg(feature = "discord-login")]
    pub session: Option<(napas_discord::DiscordClient, napas_discord::Ready)>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Lookup {
    Found,
    Absent,
    Failed(String),
}

pub enum LoginEvent {
    Unavailable(String),
    Lookup(u64, Lookup),
    Restored(u64, Result<ConnectedAccount, AuthError>),
    Reply(Result<LoginReply, AuthError>),
    Validated(Result<ConnectedAccount, AuthError>),
    LoggedOut(Result<(), String>),
}

#[cfg(not(feature = "discord-login"))]
pub fn start(
    _output: ToUISender<LoginEvent>,
    _persona: Option<String>,
    _proxy: Option<String>,
) -> Option<SyncSender<LoginCommand>> {
    None
}

#[cfg(feature = "discord-login")]
/// `persona`: its own keyring entry (None for the original Persona); `proxy`: its socks5 proxy.
pub fn start(
    output: ToUISender<LoginEvent>,
    persona: Option<String>,
    proxy: Option<String>,
) -> Option<SyncSender<LoginCommand>> {
    let path = std::env::var_os("NAPAS_ENV_FILE").map_or_else(|| ".env".into(), Into::into);
    // The token lives in the Persona's folder, sealed by the vault.
    let folder = napas_core::personas::Registry::directory(
        &crate::chat_worker::profile(),
        persona.as_deref().unwrap_or(napas_core::personas::MAIN),
    );
    Some(network::start_at(output, path, persona, proxy, folder.join("discord.token")))
}

#[cfg(feature = "discord-login")]
pub(super) mod network {
    use std::{
        fs::{self, OpenOptions},
        io::{self, Write},
        path::PathBuf,
        sync::mpsc::{self, SyncSender, TrySendError},
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    use makepad_widgets::ToUISender;
    use napas_discord::{
        AuthClient, Ready, SessionConfigError, SessionKeyring, TransportConfig,
        auth::{AuthError, AuthRequest},
        verify_session_with_diagnostics,
    };

    use super::{Account, ConnectedAccount, LoginCommand, LoginEvent, Lookup};

    /// Each credential-store operation may take this long before the UI moves on.
    const STORE_WAIT: Duration = Duration::from_secs(5);

    type Job = Box<dyn FnOnce(&SessionKeyring) + Send>;

    /// One bounded worker for native credential IO: one active job and one queued job.
    struct CredentialStore(SyncSender<Job>);

    impl CredentialStore {
        fn new(keyring: SessionKeyring) -> Self {
            let (send, recv) = mpsc::sync_channel::<Job>(1);
            std::thread::spawn(move || {
                for job in recv {
                    job(&keyring);
                }
            });
            Self(send)
        }

        /// `None` when the store is busy or did not answer in time. An operation already in
        /// progress may still finish later.
        fn run<T: Send + 'static>(
            &self,
            job: impl FnOnce(&SessionKeyring) -> T + Send + 'static,
        ) -> Option<T> {
            let (send, recv) = mpsc::sync_channel(1);
            match self.0.try_send(Box::new(move |keyring| {
                let _ = send.send(job(keyring));
            })) {
                Ok(()) => recv.recv_timeout(STORE_WAIT).ok(),
                Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => None,
            }
        }
    }

    fn account(ready: &Ready, saved: Option<bool>) -> Account {
        Account {
            name: ready
                .user
                .global_name
                .clone()
                .unwrap_or_else(|| ready.user.username.clone()),
            saved,
        }
    }

    fn log_login(attempt: &str, detail: &str) {
        let folder = crate::chat_worker::base_dir().join("Napas Client");
        let path = folder.join("discord-login.log");
        // Kept small: it is outside the vault and only needs the last few attempts.
        if fs::metadata(&path).is_ok_and(|meta| meta.len() > 64 * 1024) {
            let _ = fs::rename(&path, folder.join("discord-login.old.log"));
        }
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        // The detail (server replies) is sealed by the open vault, as in crashes.log; only the
        // time and the step stay readable.
        let detail = match napas_core::vault::seal(&path, detail.as_bytes()) {
            Ok(sealed) if napas_core::vault::is_open() => sealed.iter().map(|byte| format!("{byte:02x}")).collect(),
            // No vault in this process (the loopback bench): plain, as before.
            Ok(_) => detail.to_owned(),
            // Locked: nothing readable is written.
            Err(_) => String::new(),
        };
        let line = format!("{timestamp} {attempt}: {detail}\n");
        let append = || -> io::Result<()> {
            fs::create_dir_all(folder)?;
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)?
                .write_all(line.as_bytes())
        };
        if let Err(error) = append() {
            eprintln!("Could not write {}: {error}; {line}", path.display());
        }
    }

    pub fn start_at(
        output: ToUISender<LoginEvent>,
        env: PathBuf,
        persona: Option<String>,
        proxy: Option<String>,
        token_file: PathBuf,
    ) -> SyncSender<LoginCommand> {
        let (send, recv) = mpsc::sync_channel(8);
        std::thread::spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(_) => {
                    let _ = output.send(LoginEvent::Unavailable(
                        "Не удалось запустить сетевой поток входа".into(),
                    ));
                    return;
                }
            };
            let (config, keyring) = match TransportConfig::login_settings(&env, persona.as_deref()) {
                Ok((config, keyring)) => (config.with_proxy(proxy), keyring.sealed_at(token_file)),
                Err(error) => {
                    let _ = output.send(LoginEvent::Unavailable(format!(
                        "Вход недоступен: {}",
                        describe(&error)
                    )));
                    return;
                }
            };
            let store = CredentialStore::new(keyring);
            let mut auth: Option<AuthClient> = None;
            for command in recv {
                let event = match command {
                    LoginCommand::Restore(generation) => {
                        let found = match store.run(|keyring| keyring.load_secret()) {
                            Some(Ok(secret)) => Some(secret),
                            Some(Err(SessionConfigError::MissingCredential)) => {
                                let _ = output.send(LoginEvent::Lookup(generation, Lookup::Absent));
                                None
                            }
                            Some(Err(error)) => {
                                let _ = output.send(LoginEvent::Lookup(
                                    generation,
                                    Lookup::Failed(describe(&error)),
                                ));
                                None
                            }
                            None => {
                                let _ = output.send(LoginEvent::Lookup(
                                    generation,
                                    Lookup::Failed("системное хранилище не ответило за 5 с".into()),
                                ));
                                None
                            }
                        };
                        let Some(secret) = found else { continue };
                        if output
                            .send(LoginEvent::Lookup(generation, Lookup::Found))
                            .is_err()
                        {
                            break;
                        }
                        let result = runtime.block_on(verify_session_with_diagnostics(
                            &config,
                            &secret,
                            false,
                            |detail| log_login("restore", detail),
                        ));
                        if let Err(AuthError::Unauthorized) = result {
                            // Expiry cleanup; a missing entry is not a failure.
                            let _ = store.run(|keyring| keyring.remove());
                        }
                        LoginEvent::Restored(
                            generation,
                            result.map(|(client, ready)| ConnectedAccount {
                                account: account(&ready, Some(true)),
                                session: Some((client, ready)),
                            }),
                        )
                    }
                    LoginCommand::Prepare => {
                        match AuthClient::new(&config) {
                            Ok(client) => {
                                runtime.block_on(client.prepare());
                                auth = Some(client);
                            }
                            Err(_) => auth = None,
                        }
                        continue;
                    }
                    LoginCommand::Run(AuthRequest::Validate(secret)) => {
                        // The fingerprint belongs to one sign-in screen.
                        auth = None;
                        match runtime.block_on(verify_session_with_diagnostics(
                            &config,
                            &secret,
                            true,
                            |detail| log_login("sign-in", detail),
                        )) {
                            Ok((client, ready)) => {
                                // The token is saved only after READY was accepted.
                                let saved = store
                                    .run(move |keyring| keyring.save_secret(&secret))
                                    .map(|result| result.is_ok());
                                LoginEvent::Validated(Ok(ConnectedAccount {
                                    account: account(&ready, saved),
                                    session: Some((client, ready)),
                                }))
                            }
                            Err(error) => LoginEvent::Validated(Err(error)),
                        }
                    }
                    LoginCommand::Run(request) => {
                        if auth.is_none() {
                            auth = AuthClient::new(&config).ok();
                        }
                        let reply = match &auth {
                            Some(client) => runtime.block_on(client.send(&request)),
                            None => Err(AuthError::Network),
                        };
                        LoginEvent::Reply(reply)
                    }
                    LoginCommand::Logout => {
                        LoginEvent::LoggedOut(match store.run(|keyring| keyring.remove()) {
                            Some(Ok(())) => Ok(()),
                            Some(Err(error)) => Err(describe(&error)),
                            None => Err("системное хранилище не ответило за 5 с".into()),
                        })
                    }
                };
                if output.send(event).is_err() {
                    break;
                }
            }
        });
        send
    }

    fn describe(error: &SessionConfigError) -> String {
        match error {
            SessionConfigError::Environment => "не найден файл .env со стендом".into(),
            SessionConfigError::Missing(name) => format!("в .env нет {name}"),
            SessionConfigError::Invalid(name) => format!("неверное значение {name}"),
            SessionConfigError::UnsupportedKeyring => {
                "на этой платформе нет системного хранилища паролей".into()
            }
            SessionConfigError::MissingCredential => "сохранённого входа нет".into(),
            SessionConfigError::Keyring => "системное хранилище отклонило операцию".into(),
        }
    }
}
