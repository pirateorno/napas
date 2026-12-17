//! Native sign-in for a personal account, without IO.
//!
//! The flow follows `docs/authentication.md` from the Serein sources: email or phone with
//! password, the MFA step (authenticator app, SMS or backup code), one replay after a CAPTCHA,
//! and "sign in with a token". Every request is one attempt; a rate limit holds the whole form
//! until the wait has passed. Passwords, codes, tickets and tokens live in zeroized memory and
//! are dropped as soon as the attempt that needed them ends. Failures are fixed local labels:
//! server text is never shown or logged.
//!
//! The network half lives in `login.rs` behind the `transport` feature, so the UI can drive
//! this state machine without linking BoringSSL.

use std::{
    fmt,
    time::{Duration, Instant},
};

use serde::{Deserialize, de::IgnoredAny};
use sonic_rs::{JsonContainerTrait, JsonValueTrait};
use zeroize::Zeroizing;

/// Lower and upper bounds for a session token, matching Serein (`client-core/src/auth.rs`).
pub const MIN_TOKEN_BYTES: usize = 16;
pub const MAX_TOKEN_BYTES: usize = 2048;
pub const CAPTCHA_LIFETIME: Duration = Duration::from_secs(300);
const MAX_LOGIN_CHARS: usize = 320;
const MAX_PASSWORD_CHARS: usize = 128;
const DEFAULT_RATE_LIMIT: Duration = Duration::from_secs(5);
const MAX_RATE_LIMIT: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    #[error("Подтвердите, что входите в собственный аккаунт")]
    OwnerAcknowledgement,
    #[error("Дождитесь окончания текущей попытки входа")]
    Busy,
    #[error("Discord просит подождать {} с перед новой попыткой", whole_seconds(*.0))]
    RateLimited(Duration),
    #[error("Введите email или телефон и пароль")]
    InvalidCredentialsInput,
    #[error("Токен пустой, слишком длинный или содержит недопустимые символы")]
    InvalidToken,
    #[error("Код подтверждения состоит из 6 цифр")]
    InvalidCodeInput,
    #[error("Резервный код состоит из 8 латинских букв и цифр")]
    InvalidBackupInput,
    #[error("Discord не принял логин или пароль")]
    Rejected,
    #[error("Discord не принял код подтверждения")]
    CodeRejected,
    #[error("Время на подтверждение истекло, войдите заново")]
    TicketExpired,
    #[error(
        "Discord просит подтвердить вход с нового места: откройте письмо от Discord и войдите снова"
    )]
    NewLoginLocation,
    #[error("Discord требует завершить действие на discord.com (например, сменить пароль)")]
    RequiredAction,
    #[error("Discord требует сбросить пароль на discord.com, затем войдите снова")]
    PasswordReset,
    #[error("Discord остановил вход по причинам аккаунта, проверьте официальный клиент")]
    Restricted,
    #[error("Discord заблокировал запрос, подождите перед новой попыткой")]
    Blocked,
    #[error("Discord ответил на вход кодом HTTP {0}")]
    Status(u16),
    #[error("Аккаунту нужен ключ безопасности или passkey, форма их не поддерживает")]
    SecurityKeyOnly,
    #[error("Этот способ подтверждения недоступен для аккаунта")]
    MethodUnavailable,
    #[error("Discord запросил капчу, но окно проверки в Napas пока не подключено")]
    CaptchaUnavailable,
    #[error("Discord повторно запросил капчу, попытка остановлена")]
    CaptchaRepeated,
    #[error("Проверка капчи истекла, попробуйте снова")]
    CaptchaExpired,
    #[error("Вход отменён")]
    Cancelled,
    #[error("Это аккаунт бота, нужен личный аккаунт")]
    BotAccount,
    #[error("Сессия отозвана или токен недействителен")]
    Unauthorized,
    #[error("Discord не ответил, проверьте подключение к стенду")]
    Network,
    #[error("Сервер Discord временно недоступен")]
    Unavailable,
    #[error("Неожиданный ответ Discord")]
    UnexpectedReply,
    #[error("Нет активной попытки входа")]
    NoAttempt,
}

fn whole_seconds(duration: Duration) -> u64 {
    duration.as_secs() + u64::from(duration.subsec_nanos() > 0)
}

/// A session token held in zeroized memory. `Debug` never prints it.
pub struct SessionSecret(Zeroizing<String>);

impl SessionSecret {
    /// Accepts a token pasted by the account owner. Surrounding whitespace and one pair of
    /// surrounding double quotes are dropped, as browser storage displays the value.
    pub fn from_owner_input(input: &str) -> Result<Self, AuthError> {
        let trimmed = input.trim();
        let unquoted = trimmed
            .strip_prefix('"')
            .and_then(|inner| inner.strip_suffix('"'))
            .unwrap_or(trimmed);
        Self::new(unquoted)
    }

    pub(crate) fn new(value: &str) -> Result<Self, AuthError> {
        if value.len() < MIN_TOKEN_BYTES
            || value.len() > MAX_TOKEN_BYTES
            || value.starts_with("Bot ")
            || value.starts_with("Bearer ")
            || !value
                .bytes()
                .all(|byte| (0x21..=0x7e).contains(&byte) && byte != b'"')
        {
            return Err(AuthError::InvalidToken);
        }
        Ok(Self(Zeroizing::new(value.to_owned())))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Account ID encoded in the token's first base64 segment (unofficial). READY remains authoritative.
    pub fn account_hint(&self) -> Option<u64> {
        let encoded = self.0.split('.').next()?.trim_end_matches('=');
        if encoded.is_empty() || encoded.len() > 28 {
            return None;
        }
        let mut digits = Vec::with_capacity(21);
        let (mut bits, mut width) = (0u32, 0u32);
        for byte in encoded.bytes() {
            let value = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' | b'-' => 62,
                b'/' | b'_' => 63,
                _ => return None,
            };
            bits = (bits << 6) | u32::from(value);
            width += 6;
            if width >= 8 {
                width -= 8;
                digits.push((bits >> width) as u8);
                bits &= (1 << width) - 1;
            }
        }
        let text = std::str::from_utf8(&digits).ok()?;
        if text.is_empty() || text.len() > 20 || !text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        text.parse().ok().filter(|id| *id != 0)
    }
}

impl fmt::Debug for SessionSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SessionSecret(<redacted>)")
    }
}

/// Email or phone number with a password. Both are wiped on drop.
#[derive(Clone)]
pub struct Credentials {
    login: Zeroizing<String>,
    password: Zeroizing<String>,
}

impl Credentials {
    pub fn new(login: &str, password: &str) -> Result<Self, AuthError> {
        let login = login.trim();
        let valid = |text: &str, limit| {
            !text.is_empty()
                && text.chars().take(limit + 1).count() <= limit
                && !text.chars().any(char::is_control)
        };
        if !valid(login, MAX_LOGIN_CHARS) || !valid(password, MAX_PASSWORD_CHARS) {
            return Err(AuthError::InvalidCredentialsInput);
        }
        Ok(Self {
            login: Zeroizing::new(login.to_owned()),
            password: Zeroizing::new(password.to_owned()),
        })
    }

    pub fn login(&self) -> &str {
        &self.login
    }

    pub fn password(&self) -> &str {
        &self.password
    }
}

impl fmt::Debug for Credentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Credentials(<redacted>)")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MfaMethod {
    Totp,
    Sms,
    Backup,
}

impl MfaMethod {
    pub fn path(self) -> &'static str {
        match self {
            Self::Totp => "auth/mfa/totp",
            Self::Sms => "auth/mfa/sms",
            Self::Backup => "auth/mfa/backup",
        }
    }

    /// Normalizes a typed code as Discord's own form submits it (from Serein `login.rs`).
    pub fn code(self, input: &str) -> Result<Zeroizing<String>, AuthError> {
        let code = Zeroizing::new(match self {
            Self::Totp | Self::Sms => input
                .chars()
                .filter(char::is_ascii_digit)
                .collect::<String>(),
            Self::Backup => input
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .map(|c| c.to_ascii_lowercase())
                .collect::<String>(),
        });
        let expected = if self == Self::Backup { 8 } else { 6 };
        match (code.len() == expected, self) {
            (true, _) => Ok(code),
            (false, Self::Backup) => Err(AuthError::InvalidBackupInput),
            (false, _) => Err(AuthError::InvalidCodeInput),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MfaOptions {
    pub totp: bool,
    pub sms: bool,
    pub backup: bool,
}

impl MfaOptions {
    pub fn allows(self, method: MfaMethod) -> bool {
        match method {
            MfaMethod::Totp => self.totp,
            MfaMethod::Sms => self.sms,
            MfaMethod::Backup => self.backup,
        }
    }
}

/// An hCaptcha challenge requested by a sign-in answer. The user solves it; Prism never does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptchaChallenge {
    pub service: String,
    pub sitekey: String,
    pub rqdata: Option<String>,
    pub rqtoken: Option<String>,
    pub session_id: Option<String>,
    pub invisible: bool,
}

impl CaptchaChallenge {
    pub fn validated(
        service: String,
        sitekey: String,
        rqdata: Option<String>,
        rqtoken: Option<String>,
        session_id: Option<String>,
        invisible: bool,
    ) -> Option<Self> {
        let valid_text = |value: &str, max: usize| {
            !value.is_empty()
                && value.len() <= max
                && value.bytes().all(|b| (0x20..=0x7e).contains(&b))
        };
        let valid_opt = |value: &Option<String>, max: usize| {
            value.as_deref().is_none_or(|v| valid_text(v, max))
        };
        if service != "hcaptcha"
            || sitekey.is_empty()
            || sitekey.len() > 128
            || !sitekey
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || !valid_opt(&rqdata, 4096)
            || !valid_opt(&rqtoken, 2048)
            || !valid_opt(&session_id, 512)
        {
            return None;
        }
        Some(Self {
            service,
            sitekey,
            rqdata,
            rqtoken,
            session_id,
            invisible,
        })
    }
}

#[derive(Clone)]
pub struct CaptchaAnswer {
    pub key: Zeroizing<String>,
    pub rqtoken: Option<String>,
    pub session_id: Option<String>,
    pub expires: Instant,
}

impl CaptchaAnswer {
    pub fn new(challenge: &CaptchaChallenge, solution: String, now: Instant) -> Option<Self> {
        let valid = !solution.is_empty()
            && solution.len() <= 8192
            && solution.bytes().all(|b| (0x20..=0x7e).contains(&b));
        valid.then(|| Self {
            key: Zeroizing::new(solution),
            rqtoken: challenge.rqtoken.clone(),
            session_id: challenge.session_id.clone(),
            expires: now + CAPTCHA_LIFETIME,
        })
    }

    pub fn is_expired(&self, now: Instant) -> bool {
        now >= self.expires
    }
}

/// Which request a server answer belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Login,
    Mfa,
    SendSms,
}

pub enum LoginReply {
    Token(SessionSecret),
    Mfa {
        ticket: Zeroizing<String>,
        /// Sent back with the code when Discord issued one.
        instance: Option<String>,
        options: MfaOptions,
    },
    Captcha(CaptchaChallenge),
    SmsSent,
}

/// One HTTP answer to a sign-in request, as the transport read it.
pub struct Answer<'a> {
    pub status: u16,
    pub body: &'a [u8],
    /// `Retry-After` or `X-RateLimit-Reset-After`, in seconds.
    pub retry_after: Option<f64>,
    /// An HTML or plain-text page instead of the API's JSON (a blocking proxy).
    pub page: bool,
}

/// A ticket, instance ID or token longer than this is not one Discord issued.
const MAX_TICKET: usize = 4096;

#[derive(Deserialize)]
struct Granted {
    token: Option<String>,
    ticket: Option<String>,
    #[serde(default)]
    mfa: bool,
    totp: Option<bool>,
    sms: Option<bool>,
    backup: Option<bool>,
    login_instance_id: Option<String>,
    required_actions: Option<Vec<IgnoredAny>>,
}

impl Drop for Granted {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.token);
        zeroize::Zeroize::zeroize(&mut self.ticket);
    }
}

#[derive(Deserialize, Default)]
struct Refusal {
    code: Option<u64>,
    retry_after: Option<f64>,
    suspended_user_token: Option<IgnoredAny>,
    required_actions: Option<IgnoredAny>,
    captcha_key: Option<IgnoredAny>,
    captcha_sitekey: Option<String>,
    captcha_service: Option<String>,
    captcha_rqdata: Option<String>,
    captcha_rqtoken: Option<String>,
    captcha_session_id: Option<String>,
    #[serde(default)]
    should_serve_invisible: bool,
    #[serde(default)]
    errors: sonic_rs::Value,
}

impl Drop for Refusal {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.captcha_rqdata);
        zeroize::Zeroize::zeroize(&mut self.captcha_rqtoken);
        zeroize::Zeroize::zeroize(&mut self.captcha_session_id);
    }
}

/// Interprets one sign-in answer. Only fixed labels leave this function; the decision rules
/// follow Serein's `discord-api/src/login.rs` (MIT OR Apache-2.0).
pub fn parse_reply(stage: Stage, answer: &Answer<'_>) -> Result<LoginReply, AuthError> {
    if (200..300).contains(&answer.status) {
        if stage == Stage::SendSms {
            return Ok(LoginReply::SmsSent);
        }
        return granted(stage, answer.body);
    }
    let mut refusal = if answer.page {
        Refusal::default()
    } else {
        sonic_rs::from_slice::<Refusal>(answer.body).unwrap_or_default()
    };
    // The wait comes first, whatever else the answer carries.
    if answer.status == 429 {
        let seconds = refusal
            .retry_after
            .into_iter()
            .chain(answer.retry_after)
            .filter(|seconds| seconds.is_finite())
            .fold(1.0_f64, f64::max)
            .min(MAX_RATE_LIMIT.as_secs_f64());
        return Err(AuthError::RateLimited(
            Duration::try_from_secs_f64(seconds).unwrap_or(DEFAULT_RATE_LIMIT),
        ));
    }
    if answer.page {
        return Err(AuthError::Blocked);
    }
    if stage == Stage::Login && (refusal.captcha_key.is_some() || refusal.captcha_sitekey.is_some())
    {
        let Some(sitekey) = refusal.captcha_sitekey.take() else {
            return Err(AuthError::CaptchaUnavailable);
        };
        let service = refusal
            .captcha_service
            .take()
            .unwrap_or_else(|| "hcaptcha".into());
        let Some(challenge) = CaptchaChallenge::validated(
            service,
            sitekey,
            refusal.captcha_rqdata.take(),
            refusal.captcha_rqtoken.take(),
            refusal.captcha_session_id.take(),
            refusal.should_serve_invisible,
        ) else {
            return Err(AuthError::CaptchaUnavailable);
        };
        return Ok(LoginReply::Captcha(challenge));
    }
    match refusal.code {
        Some(60008) => return Err(AuthError::CodeRejected),
        // Unofficial: an MFA ticket or session Discord no longer accepts.
        Some(60006 | 60009) => return Err(AuthError::TicketExpired),
        _ => {}
    }
    if refusal.suspended_user_token.is_some()
        || refusal.required_actions.is_some()
        || matches!(refusal.code, Some(20013 | 40002 | 40007))
    {
        return Err(AuthError::Restricted);
    }
    match answer.status {
        401 | 403 if stage != Stage::Login => return Err(AuthError::TicketExpired),
        401 | 403 => return Err(AuthError::Restricted),
        400 => {}
        500..=599 => return Err(AuthError::Unavailable),
        status => return Err(AuthError::Status(status)),
    }
    // Unofficial: the form's field errors carry a code beside the localized text.
    Err(match field_code(&refusal.errors, 0) {
        Some("ACCOUNT_LOGIN_VERIFICATION_EMAIL") => AuthError::NewLoginLocation,
        Some("ACCOUNT_COMPROMISED_RESET_PASSWORD") => AuthError::PasswordReset,
        Some("INVALID_TOTP_CODE" | "INVALID_CODE") => AuthError::CodeRejected,
        _ => match stage {
            Stage::Login => AuthError::Rejected,
            Stage::Mfa => AuthError::CodeRejected,
            Stage::SendSms => AuthError::MethodUnavailable,
        },
    })
}

/// Reads a 2xx login or MFA answer: the token, or the second step it asks for.
fn granted(stage: Stage, body: &[u8]) -> Result<LoginReply, AuthError> {
    let mut granted =
        sonic_rs::from_slice::<Granted>(body).map_err(|_| AuthError::UnexpectedReply)?;
    // A step such as `update_password` that only Discord's own page can finish. The session
    // it came with is not used.
    if granted
        .required_actions
        .as_ref()
        .is_some_and(|actions| !actions.is_empty())
    {
        return Err(AuthError::RequiredAction);
    }
    if let Some(token) = granted.token.take() {
        let token = Zeroizing::new(token);
        return SessionSecret::new(&token)
            .map(LoginReply::Token)
            .map_err(|_| AuthError::UnexpectedReply);
    }
    let ticket = Zeroizing::new(granted.ticket.take().ok_or(AuthError::UnexpectedReply)?);
    let valid = |value: &str| {
        (1..=MAX_TICKET).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_graphic())
    };
    let instance = granted.login_instance_id.take();
    if stage != Stage::Login
        || !granted.mfa
        || !valid(&ticket)
        || instance.as_deref().is_some_and(|id| !valid(id))
    {
        return Err(AuthError::UnexpectedReply);
    }
    let options = MfaOptions {
        totp: granted.totp == Some(true),
        sms: granted.sms == Some(true),
        backup: granted.backup == Some(true),
    };
    if options == MfaOptions::default() {
        return Err(AuthError::SecurityKeyOnly);
    }
    Ok(LoginReply::Mfa {
        ticket,
        instance,
        options,
    })
}

/// The first `_errors[].code` under a form-error object, at most four fields deep.
fn field_code(errors: &sonic_rs::Value, depth: u8) -> Option<&str> {
    let fields = errors.as_object()?;
    if let Some(code) = fields
        .get(&"_errors")
        .and_then(|list| list.as_array())
        .and_then(|list| {
            list.iter()
                .find_map(|error| error.get("code").and_then(|code| code.as_str()))
        })
    {
        return Some(code);
    }
    if depth == 4 {
        return None;
    }
    fields
        .iter()
        .take(16)
        .find_map(|(_, field)| field_code(field, depth + 1))
}

/// What the form should show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Credentials,
    Submitting,
    Captcha(CaptchaChallenge),
    Mfa { options: MfaOptions, sms_sent: bool },
    Validating,
    SignedIn,
}

/// One network operation for the transport to perform.
pub enum AuthRequest {
    Login {
        credentials: Credentials,
        captcha: Option<CaptchaAnswer>,
    },
    Mfa {
        method: MfaMethod,
        code: Zeroizing<String>,
        ticket: Zeroizing<String>,
        instance: Option<String>,
    },
    SendSms {
        ticket: Zeroizing<String>,
    },
    /// Check the token with `/users/@me` and READY, then store it.
    Validate(SessionSecret),
}

impl AuthRequest {
    pub fn stage(&self) -> Option<Stage> {
        match self {
            Self::Login { .. } => Some(Stage::Login),
            Self::Mfa { .. } => Some(Stage::Mfa),
            Self::SendSms { .. } => Some(Stage::SendSms),
            Self::Validate(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pending {
    Login,
    Mfa,
    Sms,
    Validate,
}

/// The sign-in screen's state: one attempt at a time, owner acknowledgement first, and a
/// rate limit that holds back every kind of attempt until Discord's wait has passed.
pub struct LoginFlow {
    acknowledged: bool,
    phase: Phase,
    pending: Option<Pending>,
    /// Kept only while a CAPTCHA answer may replay the same login.
    credentials: Option<Credentials>,
    ticket: Option<Zeroizing<String>>,
    instance: Option<String>,
    mfa: Option<(MfaOptions, bool)>,
    captcha_replayed: bool,
    blocked_until: Option<Instant>,
}

impl Default for LoginFlow {
    fn default() -> Self {
        Self {
            acknowledged: false,
            phase: Phase::Credentials,
            pending: None,
            credentials: None,
            ticket: None,
            instance: None,
            mfa: None,
            captcha_replayed: false,
            blocked_until: None,
        }
    }
}

impl LoginFlow {
    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    pub fn acknowledged(&self) -> bool {
        self.acknowledged
    }

    pub fn set_acknowledged(&mut self, acknowledged: bool) {
        self.acknowledged = acknowledged;
    }

    pub fn is_busy(&self) -> bool {
        self.pending.is_some()
    }

    /// Remaining rate-limit wait, if any.
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        self.blocked_until
            .and_then(|until| until.checked_duration_since(now))
            .filter(|wait| !wait.is_zero())
    }

    fn gate(&self, now: Instant) -> Result<(), AuthError> {
        if !self.acknowledged {
            return Err(AuthError::OwnerAcknowledgement);
        }
        if self.pending.is_some() {
            return Err(AuthError::Busy);
        }
        match self.wait(now) {
            Some(wait) => Err(AuthError::RateLimited(wait)),
            None => Ok(()),
        }
    }

    fn start(&mut self, pending: Pending, phase: Phase) {
        self.pending = Some(pending);
        self.phase = phase;
    }

    /// Ends the attempt and wipes everything it held.
    fn reset(&mut self) {
        self.pending = None;
        self.credentials = None;
        self.ticket = None;
        self.instance = None;
        self.mfa = None;
        self.captcha_replayed = false;
        self.phase = Phase::Credentials;
    }

    fn back_to_mfa(&mut self) {
        match self.mfa {
            Some((options, sms_sent)) if self.ticket.is_some() => {
                self.phase = Phase::Mfa { options, sms_sent };
            }
            _ => self.reset(),
        }
    }

    pub fn submit_password(
        &mut self,
        login: &str,
        password: &str,
        now: Instant,
    ) -> Result<AuthRequest, AuthError> {
        self.gate(now)?;
        if self.phase != Phase::Credentials {
            return Err(AuthError::Busy);
        }
        let credentials = Credentials::new(login, password)?;
        self.credentials = Some(credentials.clone());
        self.captcha_replayed = false;
        self.start(Pending::Login, Phase::Submitting);
        Ok(AuthRequest::Login {
            credentials,
            captcha: None,
        })
    }

    /// Replays the login once with the user's CAPTCHA answer.
    pub fn answer_captcha(
        &mut self,
        answer: CaptchaAnswer,
        now: Instant,
    ) -> Result<AuthRequest, AuthError> {
        self.gate(now)?;
        let (Phase::Captcha(_), Some(credentials), false) =
            (&self.phase, &self.credentials, self.captcha_replayed)
        else {
            return Err(AuthError::NoAttempt);
        };
        if answer.is_expired(now) {
            self.reset();
            return Err(AuthError::CaptchaExpired);
        }
        let credentials = credentials.clone();
        self.captcha_replayed = true;
        self.start(Pending::Login, Phase::Submitting);
        Ok(AuthRequest::Login {
            credentials,
            captcha: Some(answer),
        })
    }

    pub fn submit_mfa(
        &mut self,
        method: MfaMethod,
        input: &str,
        now: Instant,
    ) -> Result<AuthRequest, AuthError> {
        self.gate(now)?;
        let (Phase::Mfa { options, .. }, Some(ticket)) = (&self.phase, &self.ticket) else {
            return Err(AuthError::NoAttempt);
        };
        if !options.allows(method) {
            return Err(AuthError::MethodUnavailable);
        }
        let code = method.code(input)?;
        let ticket = ticket.clone();
        self.start(Pending::Mfa, Phase::Submitting);
        Ok(AuthRequest::Mfa {
            method,
            code,
            ticket,
            instance: self.instance.clone(),
        })
    }

    pub fn request_sms(&mut self, now: Instant) -> Result<AuthRequest, AuthError> {
        self.gate(now)?;
        let (Phase::Mfa { options, .. }, Some(ticket)) = (&self.phase, &self.ticket) else {
            return Err(AuthError::NoAttempt);
        };
        if !options.sms {
            return Err(AuthError::MethodUnavailable);
        }
        let ticket = ticket.clone();
        self.start(Pending::Sms, Phase::Submitting);
        Ok(AuthRequest::SendSms { ticket })
    }

    /// "Sign in with a token": the owner pastes a session token they already hold.
    pub fn submit_token(&mut self, input: &str, now: Instant) -> Result<AuthRequest, AuthError> {
        self.gate(now)?;
        let secret = SessionSecret::from_owner_input(input)?;
        self.reset();
        self.start(Pending::Validate, Phase::Validating);
        Ok(AuthRequest::Validate(secret))
    }

    /// Leaves a CAPTCHA or MFA step and wipes the attempt. A request in flight cannot be
    /// cancelled: its answer must not land on a newer attempt.
    pub fn cancel(&mut self) -> Result<(), AuthError> {
        if self.pending.is_some() {
            return Err(AuthError::Busy);
        }
        self.reset();
        Ok(())
    }

    /// Applies the answer to a `Login`, `Mfa` or `SendSms` request. A token comes back as the
    /// next request to run (`Validate`).
    pub fn on_reply(
        &mut self,
        reply: Result<LoginReply, AuthError>,
        now: Instant,
    ) -> Result<Option<AuthRequest>, AuthError> {
        let pending = match self.pending {
            Some(Pending::Validate) | None => return Err(AuthError::NoAttempt),
            Some(pending) => pending,
        };
        self.pending = None;
        match (pending, reply) {
            (_, Err(AuthError::RateLimited(wait))) => {
                self.block(now, wait);
                match pending {
                    Pending::Login => self.reset(),
                    _ => self.back_to_mfa(),
                }
                Err(AuthError::RateLimited(wait))
            }
            (Pending::Login | Pending::Mfa, Ok(LoginReply::Token(secret))) => {
                self.reset();
                self.start(Pending::Validate, Phase::Validating);
                Ok(Some(AuthRequest::Validate(secret)))
            }
            (
                Pending::Login,
                Ok(LoginReply::Mfa {
                    ticket,
                    instance,
                    options,
                }),
            ) => {
                // The password is wiped as soon as the MFA step is reached.
                self.credentials = None;
                self.ticket = Some(ticket);
                self.instance = instance;
                self.mfa = Some((options, false));
                self.phase = Phase::Mfa {
                    options,
                    sms_sent: false,
                };
                Ok(None)
            }
            (Pending::Login, Ok(LoginReply::Captcha(challenge))) => {
                if self.captcha_replayed {
                    self.reset();
                    return Err(AuthError::CaptchaRepeated);
                }
                self.phase = Phase::Captcha(challenge);
                Ok(None)
            }
            (Pending::Sms, Ok(LoginReply::SmsSent)) => {
                if let Some((_, sent)) = &mut self.mfa {
                    *sent = true;
                }
                self.back_to_mfa();
                Ok(None)
            }
            (Pending::Mfa | Pending::Sms, Err(error @ AuthError::TicketExpired)) => {
                self.reset();
                Err(error)
            }
            (Pending::Mfa | Pending::Sms, Err(error)) => {
                self.back_to_mfa();
                Err(error)
            }
            (Pending::Login, Err(error)) => {
                self.reset();
                Err(error)
            }
            _ => {
                self.reset();
                Err(AuthError::UnexpectedReply)
            }
        }
    }

    /// Applies the result of `Validate`: READY accepted and the token stored (or kept for
    /// this session only).
    pub fn on_validated(
        &mut self,
        result: Result<(), AuthError>,
        now: Instant,
    ) -> Result<(), AuthError> {
        if self.pending != Some(Pending::Validate) {
            return Err(AuthError::NoAttempt);
        }
        self.pending = None;
        match result {
            Ok(()) => {
                self.phase = Phase::SignedIn;
                Ok(())
            }
            Err(error) => {
                if let AuthError::RateLimited(wait) = error {
                    self.block(now, wait);
                }
                self.reset();
                Err(error)
            }
        }
    }

    /// Ends an attempt whose request was never sent (the transport could not take it).
    pub fn abandon(&mut self) {
        self.reset();
    }

    /// Local logout. It does not claim remote session revocation.
    pub fn sign_out(&mut self) {
        self.reset();
        self.acknowledged = false;
    }

    fn block(&mut self, now: Instant, wait: Duration) {
        if let Some(until) = now.checked_add(wait) {
            self.blocked_until = Some(self.blocked_until.map_or(until, |old| old.max(until)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(flow: &mut LoginFlow) {
        flow.set_acknowledged(true);
    }

    #[test]
    fn owner_tokens_drop_whitespace_and_one_pair_of_quotes() {
        let secret = SessionSecret::from_owner_input("  \"abc.DEF-1234567890\"\n").unwrap();
        assert_eq!(secret.expose(), "abc.DEF-1234567890");
        assert!(!format!("{secret:?}").contains("abc"));
        assert_eq!(
            SessionSecret::from_owner_input("\"\"abc.DEF-1234567890\"\"").unwrap_err(),
            AuthError::InvalidToken
        );
        for bad in [
            "",
            "   ",
            "\"\"",
            "too-short",
            "Bot SYNTHETIC_SECRET_VALUE",
            "Bearer SYNTHETIC_SECRET_VALUE",
            "has space inside token",
            "кириллица_слишком_длинная",
        ] {
            assert!(SessionSecret::from_owner_input(bad).is_err(), "{bad:?}");
        }
        assert!(SessionSecret::from_owner_input(&"a".repeat(MAX_TOKEN_BYTES)).is_ok());
        assert!(SessionSecret::from_owner_input(&"a".repeat(MAX_TOKEN_BYTES + 1)).is_err());
        let hinted =
            SessionSecret::from_owner_input("MTIzNDU2Nzg5MDEyMzQ1Njc4.SYNTH.SYNTHETIC_FILLER")
                .unwrap();
        assert_eq!(hinted.account_hint(), Some(123_456_789_012_345_678));
    }

    #[test]
    fn mfa_codes_are_normalized_per_method() {
        assert_eq!(&*MfaMethod::Totp.code("123 456").unwrap(), "123456");
        assert_eq!(
            MfaMethod::Sms.code("12345").unwrap_err(),
            AuthError::InvalidCodeInput
        );
        assert_eq!(&*MfaMethod::Backup.code("AbCd-1234").unwrap(), "abcd1234");
        assert_eq!(
            MfaMethod::Backup.code("abcd-12").unwrap_err(),
            AuthError::InvalidBackupInput
        );
    }

    fn parse_reply(stage: Stage, status: u16, body: &[u8]) -> Result<LoginReply, AuthError> {
        super::parse_reply(
            stage,
            &Answer {
                status,
                body,
                retry_after: None,
                page: false,
            },
        )
    }

    #[test]
    fn rate_limits_take_the_longest_wait_and_blocking_pages_get_a_fixed_label() {
        let answer = |retry_after, page, body: &'static [u8]| Answer {
            status: 429,
            body,
            retry_after,
            page,
        };
        assert_eq!(
            super::parse_reply(
                Stage::Login,
                &answer(Some(4.0), false, br#"{"retry_after":2.5}"#)
            )
            .err(),
            Some(AuthError::RateLimited(Duration::from_secs(4)))
        );
        assert_eq!(
            super::parse_reply(Stage::Login, &answer(None, true, b"<html>")).err(),
            Some(AuthError::RateLimited(Duration::from_secs(1)))
        );
        let page = Answer {
            status: 403,
            body: b"<html>blocked</html>",
            retry_after: None,
            page: true,
        };
        assert_eq!(
            super::parse_reply(Stage::Login, &page).err(),
            Some(AuthError::Blocked)
        );
    }

    #[test]
    fn replies_map_to_fixed_outcomes_without_server_text() {
        let token = parse_reply(
            Stage::Login,
            200,
            br#"{"user_id":"1","token":"synthetic.token.1"}"#,
        );
        assert_eq!(token.ok().map(|_| ()), Some(()));
        assert_eq!(
            parse_reply(
                Stage::Login,
                200,
                br#"{"token":"synthetic.token.1","required_actions":["update_password"]}"#
            )
            .err(),
            Some(AuthError::RequiredAction)
        );
        let Ok(LoginReply::Mfa {
            ticket,
            instance,
            options,
        }) = parse_reply(
            Stage::Login,
            200,
            br#"{"mfa":true,"ticket":"t1","login_instance_id":"i1","totp":true,"sms":false,"backup":true,"webauthn":null}"#,
        )
        else {
            panic!("expected MFA");
        };
        assert_eq!(&*ticket, "t1");
        assert_eq!(instance.as_deref(), Some("i1"));
        assert_eq!(
            parse_reply(Stage::Mfa, 400, br#"{"code":60008,"message":"x"}"#).err(),
            Some(AuthError::CodeRejected)
        );
        assert_eq!(
            parse_reply(Stage::Mfa, 400, br#"{"code":60006}"#).err(),
            Some(AuthError::TicketExpired)
        );
        assert_eq!(
            parse_reply(Stage::Login, 400, br#"{"code":20013}"#).err(),
            Some(AuthError::Restricted)
        );
        assert_eq!(
            parse_reply(
                Stage::Login,
                400,
                br#"{"errors":{"password":{"_errors":[{"code":"ACCOUNT_COMPROMISED_RESET_PASSWORD"}]}}}"#
            )
            .err(),
            Some(AuthError::PasswordReset)
        );
        assert_eq!(
            parse_reply(Stage::Login, 418, b"{}").err(),
            Some(AuthError::Status(418))
        );
        assert_eq!(
            options,
            MfaOptions {
                totp: true,
                sms: false,
                backup: true
            }
        );
        assert_eq!(
            parse_reply(
                Stage::Login,
                200,
                br#"{"mfa":true,"ticket":"t","totp":false,"webauthn":"{}"}"#
            )
            .err(),
            Some(AuthError::SecurityKeyOnly)
        );
        let Ok(LoginReply::Captcha(challenge)) = parse_reply(
            Stage::Login,
            400,
            br#"{"captcha_key":["captcha-required"],"captcha_sitekey":"site-1","captcha_service":"hcaptcha","captcha_rqtoken":"rq","captcha_session_id":"sess-1","should_serve_invisible":true}"#,
        ) else {
            panic!("expected CAPTCHA");
        };
        assert_eq!(challenge.sitekey, "site-1");
        assert_eq!(challenge.rqtoken.as_deref(), Some("rq"));
        assert_eq!(challenge.session_id.as_deref(), Some("sess-1"));
        assert!(challenge.invisible);
        assert_eq!(
            parse_reply(
                Stage::Login,
                400,
                br#"{"code":50035,"errors":{"login":{"_errors":[{"code":"ACCOUNT_LOGIN_VERIFICATION_EMAIL","message":"server words"}]}}}"#
            )
            .err(),
            Some(AuthError::NewLoginLocation)
        );
        let rejected = parse_reply(Stage::Login, 400, br#"{"message":"server words"}"#)
            .err()
            .unwrap();
        assert_eq!(rejected, AuthError::Rejected);
        assert!(!rejected.to_string().contains("server words"));
        assert_eq!(
            parse_reply(Stage::Mfa, 400, b"{}").err(),
            Some(AuthError::CodeRejected)
        );
        assert_eq!(
            parse_reply(Stage::Mfa, 401, b"{}").err(),
            Some(AuthError::TicketExpired)
        );
        assert_eq!(
            parse_reply(Stage::Login, 429, br#"{"retry_after":2.5,"global":false}"#).err(),
            Some(AuthError::RateLimited(Duration::from_millis(2500)))
        );
        assert_eq!(
            parse_reply(Stage::Login, 503, b"oops").err(),
            Some(AuthError::Unavailable)
        );
        assert!(matches!(
            parse_reply(Stage::SendSms, 200, br#"{"phone":"+*******12"}"#),
            Ok(LoginReply::SmsSent)
        ));
    }

    #[test]
    fn attempts_require_acknowledgement_and_run_one_at_a_time() {
        let now = Instant::now();
        let mut flow = LoginFlow::default();
        assert_eq!(
            flow.submit_password("me@example.test", "pw", now).err(),
            Some(AuthError::OwnerAcknowledgement)
        );
        assert_eq!(
            flow.submit_token("synthetic.token.1", now).err(),
            Some(AuthError::OwnerAcknowledgement)
        );
        ready(&mut flow);
        assert_eq!(
            flow.submit_password(" ", "pw", now).err(),
            Some(AuthError::InvalidCredentialsInput)
        );
        let AuthRequest::Login {
            credentials,
            captcha: None,
        } = flow
            .submit_password(" me@example.test ", "pw", now)
            .unwrap()
        else {
            panic!("expected login");
        };
        assert_eq!(credentials.login(), "me@example.test");
        assert_eq!(flow.phase(), &Phase::Submitting);
        assert_eq!(
            flow.submit_token("synthetic.token.1", now).err(),
            Some(AuthError::Busy)
        );
        assert_eq!(
            flow.submit_password("a", "b", now).err(),
            Some(AuthError::Busy)
        );
    }

    #[test]
    fn mfa_step_wipes_the_password_and_keeps_the_ticket_after_a_wrong_code() {
        let now = Instant::now();
        let mut flow = LoginFlow::default();
        ready(&mut flow);
        flow.submit_password("me", "pw", now).unwrap();
        let options = MfaOptions {
            totp: true,
            sms: true,
            backup: false,
        };
        let next = flow
            .on_reply(
                Ok(LoginReply::Mfa {
                    ticket: Zeroizing::new("ticket".into()),
                    instance: Some("instance".into()),
                    options,
                }),
                now,
            )
            .unwrap();
        assert!(next.is_none());
        assert!(flow.credentials.is_none());
        assert_eq!(
            flow.phase(),
            &Phase::Mfa {
                options,
                sms_sent: false
            }
        );
        assert_eq!(
            flow.submit_mfa(MfaMethod::Backup, "abcd1234", now).err(),
            Some(AuthError::MethodUnavailable)
        );

        let AuthRequest::SendSms { ticket } = flow.request_sms(now).unwrap() else {
            panic!("expected SMS request");
        };
        assert_eq!(&*ticket, "ticket");
        flow.on_reply(Ok(LoginReply::SmsSent), now).unwrap();
        assert_eq!(
            flow.phase(),
            &Phase::Mfa {
                options,
                sms_sent: true
            }
        );

        let AuthRequest::Mfa {
            code,
            ticket,
            instance,
            ..
        } = flow.submit_mfa(MfaMethod::Sms, "111 222", now).unwrap()
        else {
            panic!("expected MFA request");
        };
        assert_eq!((code.as_str(), ticket.as_str()), ("111222", "ticket"));
        assert_eq!(instance.as_deref(), Some("instance"));
        assert_eq!(
            flow.on_reply(Err(AuthError::CodeRejected), now).err(),
            Some(AuthError::CodeRejected)
        );
        assert!(matches!(flow.phase(), Phase::Mfa { .. }));

        flow.submit_mfa(MfaMethod::Totp, "123456", now).unwrap();
        let next = flow
            .on_reply(
                Ok(LoginReply::Token(
                    SessionSecret::new("synthetic.token.1").unwrap(),
                )),
                now,
            )
            .unwrap();
        assert!(matches!(next, Some(AuthRequest::Validate(_))));
        assert!(flow.ticket.is_none());
        assert_eq!(flow.phase(), &Phase::Validating);
        flow.on_validated(Ok(()), now).unwrap();
        assert_eq!(flow.phase(), &Phase::SignedIn);
    }

    #[test]
    fn an_expired_ticket_returns_to_the_form() {
        let now = Instant::now();
        let mut flow = LoginFlow::default();
        ready(&mut flow);
        flow.submit_password("me", "pw", now).unwrap();
        flow.on_reply(
            Ok(LoginReply::Mfa {
                ticket: Zeroizing::new("t".into()),
                instance: None,
                options: MfaOptions {
                    totp: true,
                    ..MfaOptions::default()
                },
            }),
            now,
        )
        .unwrap();
        flow.submit_mfa(MfaMethod::Totp, "123456", now).unwrap();
        assert_eq!(
            flow.on_reply(Err(AuthError::TicketExpired), now).err(),
            Some(AuthError::TicketExpired)
        );
        assert_eq!(flow.phase(), &Phase::Credentials);
        assert!(flow.ticket.is_none());
    }

    #[test]
    fn a_captcha_is_replayed_once_and_a_second_challenge_stops_the_attempt() {
        let now = Instant::now();
        let challenge = CaptchaChallenge {
            service: "hcaptcha".into(),
            sitekey: "site-1".into(),
            rqdata: None,
            rqtoken: Some("rq".into()),
            session_id: Some("sess".into()),
            invisible: false,
        };
        let answer = |at: Instant| {
            CaptchaAnswer::new(&challenge, "solved".into(), at).expect("valid captcha answer")
        };
        let mut flow = LoginFlow::default();
        ready(&mut flow);
        flow.submit_password("me", "pw", now).unwrap();
        flow.on_reply(Ok(LoginReply::Captcha(challenge.clone())), now)
            .unwrap();
        assert_eq!(flow.phase(), &Phase::Captcha(challenge.clone()));
        let AuthRequest::Login {
            credentials,
            captcha: Some(sent),
        } = flow.answer_captcha(answer(now), now).unwrap()
        else {
            panic!("expected a replay");
        };
        assert_eq!(credentials.password(), "pw");
        assert_eq!(&*sent.key, "solved");
        assert_eq!(sent.session_id.as_deref(), Some("sess"));
        assert_eq!(
            flow.on_reply(Ok(LoginReply::Captcha(challenge.clone())), now)
                .err(),
            Some(AuthError::CaptchaRepeated)
        );
        assert_eq!(flow.phase(), &Phase::Credentials);
        assert!(flow.credentials.is_none());

        flow.submit_password("me", "pw", now).unwrap();
        assert_eq!(flow.cancel().err(), Some(AuthError::Busy));
        flow.on_reply(Ok(LoginReply::Captcha(challenge.clone())), now)
            .unwrap();
        assert_eq!(
            flow.answer_captcha(answer(now), now + CAPTCHA_LIFETIME)
                .err(),
            Some(AuthError::CaptchaExpired)
        );
        flow.submit_password("me", "pw", now).unwrap();
        flow.on_reply(Ok(LoginReply::Captcha(challenge.clone())), now)
            .unwrap();
        flow.cancel().unwrap();
        assert!(flow.credentials.is_none());
        assert!(flow.answer_captcha(answer(now), now).is_err());
    }

    #[test]
    fn a_rate_limit_holds_every_attempt_until_the_wait_passes() {
        let now = Instant::now();
        let mut flow = LoginFlow::default();
        ready(&mut flow);
        flow.submit_password("me", "pw", now).unwrap();
        let wait = Duration::from_secs(3);
        assert_eq!(
            flow.on_reply(Err(AuthError::RateLimited(wait)), now).err(),
            Some(AuthError::RateLimited(wait))
        );
        assert_eq!(flow.phase(), &Phase::Credentials);
        let later = now + Duration::from_secs(1);
        assert_eq!(
            flow.submit_token("synthetic.token.1", later).err(),
            Some(AuthError::RateLimited(Duration::from_secs(2)))
        );
        assert!(flow.submit_password("me", "pw", later).is_err());
        assert_eq!(flow.wait(now + wait), None);
        assert!(flow.submit_token("synthetic.token.1", now + wait).is_ok());
        assert_eq!(
            AuthError::RateLimited(Duration::from_millis(1500)).to_string(),
            "Discord просит подождать 2 с перед новой попыткой"
        );
    }

    #[test]
    fn a_failed_validation_and_logout_return_to_an_unacknowledged_form() {
        let now = Instant::now();
        let mut flow = LoginFlow::default();
        ready(&mut flow);
        flow.submit_token("\"synthetic.token.1\"", now).unwrap();
        assert_eq!(
            flow.on_reply(Ok(LoginReply::SmsSent), now).err(),
            Some(AuthError::NoAttempt)
        );
        assert_eq!(
            flow.on_validated(Err(AuthError::BotAccount), now).err(),
            Some(AuthError::BotAccount)
        );
        assert_eq!(flow.phase(), &Phase::Credentials);
        flow.submit_token("synthetic.token.1", now).unwrap();
        flow.on_validated(Ok(()), now).unwrap();
        flow.sign_out();
        assert!(!flow.acknowledged());
        assert_eq!(flow.phase(), &Phase::Credentials);
    }
}
