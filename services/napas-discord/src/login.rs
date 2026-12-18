//! Network half of native sign-in, using the configured transport endpoint policy.
//!
//! Follows Serein's `crates/discord-api/src/login.rs` (MIT OR Apache-2.0): pre-login
//! `GET /experiments?with_guild_experiments=true` + `GET /auth/location-metadata`,
//! `Referer`/`Origin` and desktop headers, zeroized request bodies, and `https://discord.com/app`
//! web build discovery for remote sessions.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use bytes::Bytes;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use url::Url;
use wreq::{
    Client, Method, StatusCode,
    header::{CONTENT_TYPE, HeaderMap, HeaderValue, ORIGIN, REFERER},
    redirect::Policy,
};
use zeroize::Zeroizing;

use crate::{
    ConfiguredTransport, DiscordClient, DiscordError, Ready,
    auth::{Answer, AuthError, AuthRequest, LoginReply, SessionSecret, parse_reply},
    device, fingerprint,
    rest::{CONNECT_TIMEOUT, read_body},
};

const MAX_AUTH_BODY: usize = 64 * 1024;
const MAX_EXPERIMENTS_BODY: usize = 4 * 1024 * 1024;
#[cfg(not(test))]
const MAX_APP_PAGE: usize = 1024 * 1024;
const MAX_FINGERPRINT: usize = 256;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const EXPERIMENTS_TIMEOUT: Duration = Duration::from_secs(10);
const METADATA_TIMEOUT: Duration = Duration::from_secs(5);
const LOGIN_PAGE: &str = "https://discord.com/login";
const LOGIN_ORIGIN: &str = "https://discord.com";
#[cfg(not(test))]
const APP_PAGE: &str = "https://discord.com/app";
/// Base64 of `{"location":"/login"}`.
const LOGIN_CONTEXT_PROPERTIES: &str = "eyJsb2NhdGlvbiI6Ii9sb2dpbiJ9";
/// How long a fresh or restored session may take to reach READY.
pub const READY_TIMEOUT: Duration = Duration::from_secs(15);

/// Unauthenticated client for the sign-in requests. It never carries an Authorization header.
pub struct AuthClient {
    transport: Client,
    rest_url: Url,
    allow_discord_remote: bool,
    custom_headers: HeaderMap,
    cookies: Arc<device::Device>,
    /// Issued by the server in `GET /experiments`, kept for this sign-in screen only.
    /// `Some(None)` records that a prepare attempt already ran and got no fingerprint.
    fingerprint: Mutex<Option<Option<HeaderValue>>>,
}

#[derive(Deserialize)]
struct Experiments {
    fingerprint: Option<String>,
}

/// Reads the current web `BUILD_NUMBER` from `https://discord.com/app` once per process
/// when remote Discord is enabled.
async fn read_build_number(cookies: &device::Device) {
    static READ: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();
    READ.get_or_init(|| async {
        #[cfg(not(test))]
        {
            let fetch = async {
                let Ok(url) = Url::parse(APP_PAGE) else {
                    return None;
                };
                let client = Client::builder()
                    .tls_options(fingerprint::desktop_tls())
                    .redirect(Policy::none())
                    .no_proxy()
                    .connect_timeout(CONNECT_TIMEOUT)
                    .build()
                    .ok()?;
                let mut request = client
                    .get(url.as_str())
                    .header(
                        wreq::header::ACCEPT,
                        "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8,application/signed-exchange;v=b3;q=0.7",
                    )
                    .header(wreq::header::ACCEPT_LANGUAGE, fingerprint::accept_language())
                    .header(wreq::header::USER_AGENT, fingerprint::user_agent())
                    .header("priority", "u=0, i")
                    .header("sec-fetch-dest", "document")
                    .header("sec-fetch-mode", "navigate")
                    .header("sec-fetch-site", "none")
                    .header("upgrade-insecure-requests", "1");
                let mut cookie_headers = HeaderMap::new();
                cookies.apply(&url, &mut cookie_headers);
                if let Some(cookie) = cookie_headers.get(wreq::header::COOKIE) {
                    request = request.header(wreq::header::COOKIE, cookie.clone());
                }
                let response = request.send().await.ok()?;
                cookies.observe(&url, response.headers());
                if !response.status().is_success() {
                    return None;
                }
                let page = read_body(response, MAX_APP_PAGE).await.ok()?;
                Some(fingerprint::adopt_build_number(&String::from_utf8_lossy(
                    &page,
                )))
            };
            let _ = tokio::time::timeout(Duration::from_secs(5), fetch).await;
        }
        #[cfg(test)]
        let _ = cookies;
    })
    .await;
}

impl AuthClient {
    pub fn new(config: impl Into<ConfiguredTransport>) -> Result<Self, DiscordError> {
        let (config, allow_discord_remote) = config
            .into()
            .without_authorization()
            .into_validated_with_policy()?;
        let builder = if allow_discord_remote {
            Client::builder().tls_options(fingerprint::desktop_tls())
        } else {
            Client::builder()
        };
        let transport = builder
            .default_headers(config.headers.clone())
            .redirect(Policy::none())
            .no_proxy()
            .connect_timeout(CONNECT_TIMEOUT)
            .build()?;
        Ok(Self {
            transport,
            rest_url: config.rest_url,
            allow_discord_remote,
            custom_headers: config.headers,
            cookies: device::store().clone(),
            fingerprint: Mutex::new(None),
        })
    }

    pub fn has_fingerprint(&self) -> bool {
        self.fingerprint
            .try_lock()
            .ok()
            .and_then(|slot| slot.as_ref().and_then(|value| value.as_ref()).map(|_| ()))
            .is_some()
    }

    /// The sign-in page's opening requests: `GET /experiments?with_guild_experiments=true`
    /// (with `X-Context-Properties`, whose fingerprint is sent as `X-Fingerprint` from then on)
    /// and `GET /auth/location-metadata`. Sign-in proceeds without them.
    pub async fn prepare(&self) {
        let _ = self.ensure_prepared().await;
    }

    async fn ensure_prepared(&self) -> Option<HeaderValue> {
        let mut slot = self.fingerprint.lock().await;
        if let Some(known) = &*slot {
            return known.clone();
        }
        if self.allow_discord_remote {
            read_build_number(&self.cookies).await;
        }
        let fingerprint = async {
            let answer = self
                .call_with_options(
                    Method::GET,
                    "experiments?with_guild_experiments=true",
                    None,
                    None,
                    None,
                    Some(LOGIN_CONTEXT_PROPERTIES),
                    EXPERIMENTS_TIMEOUT,
                    MAX_EXPERIMENTS_BODY,
                )
                .await
                .ok()?;
            if !answer.status.is_success() {
                return None;
            }
            let experiments = sonic_rs::from_slice::<Experiments>(&answer.body).ok()?;
            let fingerprint = experiments.fingerprint?;
            let valid = (1..=MAX_FINGERPRINT).contains(&fingerprint.len())
                && fingerprint.bytes().all(|byte| byte.is_ascii_graphic());
            valid.then(|| HeaderValue::from_str(&fingerprint).ok())?
        }
        .await;
        let _ = self
            .call_with_options(
                Method::GET,
                "auth/location-metadata",
                None,
                fingerprint.as_ref(),
                None,
                None,
                METADATA_TIMEOUT,
                MAX_AUTH_BODY,
            )
            .await;
        *slot = Some(fingerprint.clone());
        fingerprint
    }

    /// Sends one `Login`, `Mfa` or `SendSms` request. Nothing is retried.
    pub async fn send(&self, request: &AuthRequest) -> Result<LoginReply, AuthError> {
        #[derive(Serialize)]
        struct LoginBody<'a> {
            login: &'a str,
            password: &'a str,
            undelete: bool,
            login_source: Option<&'a str>,
            gift_code_sku_id: Option<&'a str>,
        }
        #[derive(Serialize)]
        struct CodeBody<'a> {
            code: &'a str,
            ticket: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            login_instance_id: Option<&'a str>,
            login_source: Option<&'a str>,
            gift_code_sku_id: Option<&'a str>,
        }
        #[derive(Serialize)]
        struct TicketBody<'a> {
            ticket: &'a str,
        }
        if let AuthRequest::Login {
            captcha: Some(answer),
            ..
        } = request
            && answer.is_expired(Instant::now())
        {
            return Err(AuthError::CaptchaExpired);
        }
        let encode = |result: sonic_rs::Result<Vec<u8>>| {
            result
                .map(Zeroizing::new)
                .map_err(|_| AuthError::UnexpectedReply)
        };
        let (path, body, captcha) = match request {
            AuthRequest::Login {
                credentials,
                captcha,
            } => (
                "auth/login",
                encode(sonic_rs::to_vec(&LoginBody {
                    login: credentials.login(),
                    password: credentials.password(),
                    undelete: false,
                    login_source: None,
                    gift_code_sku_id: None,
                }))?,
                captcha.as_ref(),
            ),
            AuthRequest::Mfa {
                method,
                code,
                ticket,
                instance,
            } => (
                method.path(),
                encode(sonic_rs::to_vec(&CodeBody {
                    code,
                    ticket,
                    login_instance_id: instance.as_deref(),
                    login_source: None,
                    gift_code_sku_id: None,
                }))?,
                None,
            ),
            AuthRequest::SendSms { ticket } => (
                "auth/mfa/sms/send",
                encode(sonic_rs::to_vec(&TicketBody { ticket }))?,
                None,
            ),
            AuthRequest::Validate(_) => return Err(AuthError::NoAttempt),
        };
        let stage = request.stage().ok_or(AuthError::NoAttempt)?;
        let fingerprint = self.ensure_prepared().await;
        let reply = self
            .call_with_options(
                Method::POST,
                path,
                Some(body),
                fingerprint.as_ref(),
                captcha.map(|answer| {
                    (
                        answer.key.as_str(),
                        answer.rqtoken.as_deref(),
                        answer.session_id.as_deref(),
                    )
                }),
                None,
                REQUEST_TIMEOUT,
                MAX_AUTH_BODY,
            )
            .await
            .map_err(|error| match error {
                DiscordError::BodyLimit => AuthError::UnexpectedReply,
                _ => AuthError::Network,
            })?;
        parse_reply(
            stage,
            &Answer {
                status: reply.status.as_u16(),
                body: &reply.body,
                retry_after: reply.retry_after,
                page: reply.page,
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    async fn call_with_options(
        &self,
        method: Method,
        path: &str,
        body: Option<Zeroizing<Vec<u8>>>,
        fingerprint: Option<&HeaderValue>,
        captcha: Option<(&str, Option<&str>, Option<&str>)>,
        context_properties: Option<&str>,
        timeout: Duration,
        max_body: usize,
    ) -> Result<RawAnswer, DiscordError> {
        let url = self
            .rest_url
            .join(path)
            .map_err(|_| DiscordError::InvalidTransport)?;
        let write = method != Method::GET;
        let mut request = self
            .transport
            .request(method, url.as_str())
            .timeout(timeout);
        if self.allow_discord_remote {
            let mut desktop = self.custom_headers.clone();
            fingerprint::apply_desktop_headers(
                &mut desktop,
                LOGIN_PAGE,
                write.then_some(LOGIN_ORIGIN),
            );
            self.cookies.apply(&url, &mut desktop);
            for (name, value) in &desktop {
                if !self.custom_headers.contains_key(name) {
                    request = request.header(name, value.clone());
                }
            }
        } else {
            if !self.custom_headers.contains_key(REFERER) {
                request = request.header(REFERER, LOGIN_PAGE);
            }
            if write && !self.custom_headers.contains_key(ORIGIN) {
                request = request.header(ORIGIN, LOGIN_ORIGIN);
            }
        }
        if let Some(context) = context_properties {
            request = request.header("x-context-properties", context);
        }
        if let Some(fingerprint) = fingerprint {
            request = request.header("x-fingerprint", fingerprint.clone());
        }
        if let Some((key, rqtoken, session_id)) = captcha {
            let mut key =
                HeaderValue::from_str(key).map_err(|_| DiscordError::UnexpectedPayload)?;
            key.set_sensitive(true);
            request = request.header("x-captcha-key", key);
            if let Some(rqtoken) = rqtoken {
                let mut value =
                    HeaderValue::from_str(rqtoken).map_err(|_| DiscordError::UnexpectedPayload)?;
                value.set_sensitive(true);
                request = request.header("x-captcha-rqtoken", value);
            }
            if let Some(session_id) = session_id {
                let mut value = HeaderValue::from_str(session_id)
                    .map_err(|_| DiscordError::UnexpectedPayload)?;
                value.set_sensitive(true);
                request = request.header("x-captcha-session-id", value);
            }
        }
        if let Some(body) = body {
            request = request
                .header(CONTENT_TYPE, "application/json")
                // The transport's copy is wiped when dropped.
                .body(Bytes::from_owner(body));
        }
        let response = request.send().await?;
        if self.allow_discord_remote {
            self.cookies.observe(&url, response.headers());
        }
        let status = response.status();
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<f64>().ok())
        };
        let retry_after = header("retry-after").or_else(|| header("x-ratelimit-reset-after"));
        let page = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("text/html") || value.starts_with("text/plain"));
        let body = match read_body(response, max_body).await {
            Ok(body) => Zeroizing::new(body),
            // The wait a rate limit asks for is in its status and headers, body or not.
            Err(_) if status == StatusCode::TOO_MANY_REQUESTS => Zeroizing::default(),
            Err(error) => return Err(error),
        };
        Ok(RawAnswer {
            status,
            retry_after,
            page,
            body,
        })
    }
}

struct RawAnswer {
    status: StatusCode,
    retry_after: Option<f64>,
    page: bool,
    body: Zeroizing<Vec<u8>>,
}

/// Builds an authorized client for `secret`, checks the account and waits for READY.
///
/// A new sign-in (`check_user`) verifies `/users/@me` first and rejects a bot account. A saved
/// login skips that request: the accepted READY supplies the identity. Opening a socket is not
/// success; only READY of a normal user is.
pub async fn verify_session(
    config: impl Into<ConfiguredTransport>,
    secret: &SessionSecret,
    check_user: bool,
) -> Result<(DiscordClient, Ready), AuthError> {
    verify_session_with_diagnostics(config, secret, check_user, |_| {}).await
}

/// Runs the same validation and reports sanitized progress and diagnostics.
pub async fn verify_session_with_diagnostics(
    config: impl Into<ConfiguredTransport>,
    secret: &SessionSecret,
    check_user: bool,
    report: impl Fn(&str),
) -> Result<(DiscordClient, Ready), AuthError> {
    let failed = |stage: &str, error: DiscordError| {
        let detail = match &error {
            DiscordError::Json(source) => format!(
                "{error}: {:?}, line {}, column {}",
                source.classify(),
                source.line(),
                source.column()
            ),
            DiscordError::InvalidReady { source, location } => format!(
                "{error} near {location}: {:?}, line {}, column {}",
                source.classify(),
                source.line(),
                source.column()
            ),
            DiscordError::Transport(error) => {
                if let Some(status) = error.status() {
                    format!("HTTP {}", status.as_u16())
                } else if error.is_timeout() {
                    "transport timeout".into()
                } else if error.is_connect() {
                    "connection failed".into()
                } else {
                    "transport failed".into()
                }
            }
            _ => error.to_string(),
        };
        report(&format!("{stage}: {detail}"));
        classify(error)
    };
    let config = config.into().with_session(secret).map_err(|_| {
        report("session: invalid Authorization header");
        AuthError::InvalidToken
    })?;
    if config.is_remote() {
        read_build_number(device::store()).await;
    }
    let client = DiscordClient::new(config).map_err(|error| failed("client setup", error))?;
    let expected = if check_user {
        report("GET /users/@me: started");
        let user = client
            .current_user()
            .await
            .map_err(|error| failed("GET /users/@me", error))?;
        if user.bot {
            report("GET /users/@me: bot accounts are unsupported");
            return Err(AuthError::BotAccount);
        }
        report("GET /users/@me: accepted");
        Some(user.id)
    } else {
        None
    };
    report("Gateway: waiting for READY");
    let ready = tokio::time::timeout(READY_TIMEOUT, client.await_ready())
        .await
        .map_err(|_| {
            report("Gateway: timed out waiting for READY");
            AuthError::Network
        })?
        .map_err(|error| failed("Gateway", error))?;
    report(ready.read_state_diagnostics());
    if ready.user.bot {
        report("Gateway READY: bot accounts are unsupported");
        return Err(AuthError::BotAccount);
    }
    if expected.is_some_and(|id| id != ready.user.id) {
        report("Gateway READY: user does not match GET /users/@me");
        return Err(AuthError::UnexpectedReply);
    }
    report("Gateway READY: session accepted");
    Ok((client, ready))
}

/// Maps transport failures to fixed sign-in labels. Revocation is HTTP 401 or Gateway close 4004.
pub fn classify(error: DiscordError) -> AuthError {
    match error {
        DiscordError::AuthenticationFailed => AuthError::Unauthorized,
        DiscordError::Http(status) => match status.as_u16() {
            // 403 is also a WAF/region block: only 401 means the token is revoked.
            401 => AuthError::Unauthorized,
            429 => AuthError::RateLimited(Duration::from_secs(5)),
            500..=599 => AuthError::Unavailable,
            _ => AuthError::UnexpectedReply,
        },
        DiscordError::Transport(_)
        | DiscordError::GatewayTimeout
        | DiscordError::GatewayClosed
        | DiscordError::InvalidTransport => AuthError::Network,
        _ => AuthError::UnexpectedReply,
    }
}
