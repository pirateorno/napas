use std::{collections::HashMap, net::IpAddr, ops::Deref, path::Path};

#[cfg(any(target_os = "linux", target_os = "ios"))]
use keyring_core::{self as keyring, api::CredentialStoreApi};
use sonic_rs::{JsonValueMutTrait, Value};
use url::Url;
use wreq::header::{AUTHORIZATION, HOST, HeaderMap, HeaderName, HeaderValue, PROXY_AUTHORIZATION};

use crate::{DiscordError, auth::SessionSecret};

/// Keyring profile used by the sign-in screen when `.env` names none.
pub const DEFAULT_PROFILE: &str = "discord";

#[derive(Debug, thiserror::Error)]
pub enum SessionConfigError {
    #[error("unable to read configuration from .env")]
    Environment,
    #[error("missing .env setting {0}")]
    Missing(&'static str),
    #[error("invalid value for {0}")]
    Invalid(&'static str),
    #[error("no native keyring backend is configured for this platform")]
    UnsupportedKeyring,
    #[error("the configured profile has no authorization in the keyring")]
    MissingCredential,
    #[error("the operating system credential store rejected the operation")]
    Keyring,
}

/// Stores one opaque local Authorization value per profile in the native credential store.
pub struct SessionKeyring {
    #[cfg(any(windows, target_os = "macos", target_os = "ios", target_os = "linux"))]
    entry: keyring::Entry,
}

impl SessionKeyring {
    /// The loopback test bench's entry.
    pub fn new(profile: &str) -> Result<Self, SessionConfigError> {
        Self::for_mode(profile, false)
    }

    /// Remote Discord and the loopback bench never share a stored Authorization: a secret
    /// saved for one is never sent to the other when `.env` switches mode.
    pub fn for_mode(profile: &str, remote: bool) -> Result<Self, SessionConfigError> {
        if profile.is_empty()
            || profile.len() > 100
            || !profile
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
        {
            return Err(SessionConfigError::Invalid("NAPAS_SESSION_PROFILE"));
        }
        #[cfg(any(windows, target_os = "macos", target_os = "ios", target_os = "linux"))]
        {
            let service = if remote { "napas-discord-remote" } else { "napas-discord-loopback" };
            #[cfg(any(windows, target_os = "macos"))]
            let entry = keyring::Entry::new(service, profile).map_err(keyring_error)?;
            // keyring 3 used keyring-rs:{user}@{service}, not the new keyring: prefix.
            #[cfg(target_os = "linux")]
            let store = linux_keyutils_keyring_store::Store::new_with_configuration(
                &HashMap::from([("prefix", "keyring-rs:")]),
            );
            #[cfg(target_os = "ios")]
            let store = apple_native_keyring_store::protected::Store::new();
            #[cfg(any(target_os = "linux", target_os = "ios"))]
            let entry = store
                .and_then(|store| store.build(service, profile, None))
                .map_err(keyring_error)?;
            Ok(Self { entry })
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "ios", target_os = "linux")))]
        Err(SessionConfigError::UnsupportedKeyring)
    }

    pub fn save(&self, authorization: &str) -> Result<(), SessionConfigError> {
        authorization_header(authorization.as_bytes())?;
        #[cfg(any(windows, target_os = "macos", target_os = "ios", target_os = "linux"))]
        return self
            .entry
            .set_secret(authorization.as_bytes())
            .map_err(keyring_error);
        #[cfg(not(any(windows, target_os = "macos", target_os = "ios", target_os = "linux")))]
        Err(SessionConfigError::UnsupportedKeyring)
    }

    /// Stores a validated session token. Call only after READY was accepted.
    pub fn save_secret(&self, secret: &SessionSecret) -> Result<(), SessionConfigError> {
        self.save(secret.expose())
    }

    /// Loads the saved token for a sign-in restore.
    pub fn load_secret(&self) -> Result<SessionSecret, SessionConfigError> {
        #[cfg(any(windows, target_os = "macos", target_os = "ios", target_os = "linux"))]
        {
            let bytes = zeroize::Zeroizing::new(self.entry.get_secret().map_err(keyring_error)?);
            std::str::from_utf8(&bytes)
                .ok()
                .and_then(|text| SessionSecret::new(text).ok())
                .ok_or(SessionConfigError::Invalid("Authorization"))
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "ios", target_os = "linux")))]
        Err(SessionConfigError::UnsupportedKeyring)
    }

    pub fn load(&self) -> Result<HeaderValue, SessionConfigError> {
        #[cfg(any(windows, target_os = "macos", target_os = "ios", target_os = "linux"))]
        {
            let secret = zeroize::Zeroizing::new(self.entry.get_secret().map_err(keyring_error)?);
            authorization_header(&secret)
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "ios", target_os = "linux")))]
        Err(SessionConfigError::UnsupportedKeyring)
    }

    pub fn remove(&self) -> Result<(), SessionConfigError> {
        #[cfg(any(windows, target_os = "macos", target_os = "ios", target_os = "linux"))]
        return match self.entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(keyring_error(error)),
        };
        #[cfg(not(any(windows, target_os = "macos", target_os = "ios", target_os = "linux")))]
        Err(SessionConfigError::UnsupportedKeyring)
    }
}

#[cfg(any(windows, target_os = "macos", target_os = "ios", target_os = "linux"))]
fn keyring_error(error: keyring::Error) -> SessionConfigError {
    match error {
        keyring::Error::NoEntry => SessionConfigError::MissingCredential,
        _ => SessionConfigError::Keyring,
    }
}

fn authorization_header(bytes: &[u8]) -> Result<HeaderValue, SessionConfigError> {
    let mut value =
        HeaderValue::from_bytes(bytes).map_err(|_| SessionConfigError::Invalid("Authorization"))?;
    if value.to_str().map_or(true, |text| text.trim().is_empty()) {
        return Err(SessionConfigError::Invalid("Authorization"));
    }
    value.set_sensitive(true);
    Ok(value)
}

/// Transport settings. Programmatically constructed settings are loopback-only.
#[derive(Clone)]
pub struct TransportConfig {
    pub rest_url: Url,
    pub gateway_url: Url,
    pub headers: HeaderMap,
    pub authorization: Option<HeaderValue>,
    pub identify: Value,
}

/// Transport settings with the endpoint policy explicitly selected in the configuration file.
#[derive(Clone)]
pub struct ConfiguredTransport {
    config: TransportConfig,
    allow_discord_remote: bool,
}

impl Deref for ConfiguredTransport {
    type Target = TransportConfig;

    fn deref(&self) -> &Self::Target {
        &self.config
    }
}

impl From<TransportConfig> for ConfiguredTransport {
    fn from(config: TransportConfig) -> Self {
        Self {
            config,
            allow_discord_remote: false,
        }
    }
}

impl From<&TransportConfig> for ConfiguredTransport {
    fn from(config: &TransportConfig) -> Self {
        config.clone().into()
    }
}

impl From<&ConfiguredTransport> for ConfiguredTransport {
    fn from(config: &ConfiguredTransport) -> Self {
        config.clone()
    }
}

impl ConfiguredTransport {
    pub(crate) fn is_remote(&self) -> bool {
        self.allow_discord_remote
    }

    pub(crate) fn without_authorization(mut self) -> Self {
        self.config.authorization = None;
        self.config.headers.remove(AUTHORIZATION);
        self
    }

    pub(crate) fn with_session(
        mut self,
        secret: &SessionSecret,
    ) -> Result<Self, SessionConfigError> {
        self.config.authorization = Some(authorization_header(secret.expose().as_bytes())?);
        Ok(self)
    }

    pub(crate) fn into_validated_with_policy(
        mut self,
    ) -> Result<(TransportConfig, bool), DiscordError> {
        self.config.validate(self.allow_discord_remote)?;
        if let Some(token) = self
            .config
            .headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
        {
            let token = Value::from(token);
            self.config.insert_identify_token(token);
        }
        Ok((self.config, self.allow_discord_remote))
    }
}

impl TransportConfig {
    /// Reads an explicit .env file without exporting configuration into the process environment.
    pub fn from_env_file(
        path: impl AsRef<Path>,
    ) -> Result<ConfiguredTransport, SessionConfigError> {
        let (mut config, profile) = Self::read_env(path)?;
        if let Some(profile) = profile {
            config.config.authorization =
                Some(SessionKeyring::for_mode(&profile, config.allow_discord_remote)?.load()?);
        }
        Ok(config)
    }

    /// Settings for the sign-in screen: the transport without any Authorization, and the
    /// keyring profile (`NAPAS_SESSION_PROFILE`, or `discord`). The keyring is not read.
    pub fn login_settings(
        path: impl AsRef<Path>,
    ) -> Result<(ConfiguredTransport, SessionKeyring), SessionConfigError> {
        let (config, profile) = Self::read_env(path)?;
        let keyring = SessionKeyring::for_mode(profile.as_deref().unwrap_or(DEFAULT_PROFILE), config.allow_discord_remote)?;
        Ok((config, keyring))
    }

    fn read_env(
        path: impl AsRef<Path>,
    ) -> Result<(ConfiguredTransport, Option<String>), SessionConfigError> {
        let settings: HashMap<String, String> = dotenvy::from_path_iter(path)
            .and_then(Iterator::collect)
            .map_err(|_| SessionConfigError::Environment)?;
        let get = |name| settings.get(name).ok_or(SessionConfigError::Missing(name));
        let rest_url = Url::parse(get("NAPAS_REST_URL")?)
            .map_err(|_| SessionConfigError::Invalid("NAPAS_REST_URL"))?;
        let gateway_url = Url::parse(get("NAPAS_GATEWAY_URL")?)
            .map_err(|_| SessionConfigError::Invalid("NAPAS_GATEWAY_URL"))?;
        let identify = sonic_rs::from_str(get("NAPAS_IDENTIFY_JSON")?)
            .map_err(|_| SessionConfigError::Invalid("NAPAS_IDENTIFY_JSON"))?;
        let mut headers = HeaderMap::new();
        if let Some(raw) = settings.get("NAPAS_HEADERS_JSON") {
            let values: HashMap<String, String> = sonic_rs::from_str(raw)
                .map_err(|_| SessionConfigError::Invalid("NAPAS_HEADERS_JSON"))?;
            for (name, value) in values {
                let name = HeaderName::try_from(name)
                    .map_err(|_| SessionConfigError::Invalid("NAPAS_HEADERS_JSON"))?;
                if [AUTHORIZATION, PROXY_AUTHORIZATION, HOST].contains(&name) {
                    return Err(SessionConfigError::Invalid("NAPAS_HEADERS_JSON"));
                }
                let value = HeaderValue::try_from(value)
                    .map_err(|_| SessionConfigError::Invalid("NAPAS_HEADERS_JSON"))?;
                headers.insert(name, value);
            }
        }
        let mut config = Self {
            rest_url,
            gateway_url,
            headers,
            authorization: None,
            identify,
        };
        let allow_discord_remote = settings
            .get("NAPAS_ALLOW_DISCORD_REMOTE")
            .is_some_and(|value| value == "1");
        config
            .validate(allow_discord_remote)
            .map_err(|_| SessionConfigError::Invalid("transport URLs"))?;
        let config = ConfiguredTransport {
            config,
            allow_discord_remote,
        };
        Ok((config, settings.get("NAPAS_SESSION_PROFILE").cloned()))
    }

    fn validate(&mut self, allow_discord_remote: bool) -> Result<(), DiscordError> {
        let valid_endpoints = if allow_discord_remote {
            endpoint(&self.rest_url, "https", |host| {
                matches!(
                    host,
                    "discord.com" | "ptb.discord.com" | "canary.discord.com"
                )
            }) && endpoint(&self.gateway_url, "wss", |host| {
                host.strip_suffix(".discord.gg")
                    .is_some_and(|subdomain| !subdomain.is_empty())
            })
        } else {
            endpoint(&self.rest_url, "http", loopback)
                && endpoint(&self.gateway_url, "ws", loopback)
        };
        if !valid_endpoints || self.rest_url.query().is_some() || self.headers.contains_key(HOST) {
            return Err(DiscordError::InvalidTransport);
        }
        if !self.rest_url.path().ends_with('/') {
            self.rest_url
                .set_path(&format!("{}/", self.rest_url.path()));
        }
        if let Some(mut authorization) = self.authorization.take() {
            authorization.set_sensitive(true);
            self.headers.insert(AUTHORIZATION, authorization);
        }
        if let Some(authorization) = self.headers.get_mut(AUTHORIZATION) {
            authorization.set_sensitive(true);
        }
        Ok(())
    }

    fn insert_identify_token(&mut self, token: Value) {
        if let Some(data) = self
            .identify
            .get_mut("d")
            .and_then(|value| value.as_object_mut())
        {
            data.insert("token", token);
        }
    }
}

fn endpoint(url: &Url, scheme: &str, host_allowed: impl FnOnce(&str) -> bool) -> bool {
    url.scheme() == scheme
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.host_str().is_some_and(host_allowed)
}

fn loopback(host: &str) -> bool {
    host.trim_matches(['[', ']'])
        .parse::<IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}
