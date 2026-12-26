//! Spotify Web API for the «Музыка» tab: sign-in with PKCE (no client
//! secret), the playing track with its cover, and playback control (Premium).
//!
//! The refresh token lives in the OS credential store, never on disk.

use std::{
    env,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use wreq::{Client, Method, StatusCode};
use zeroize::Zeroizing;

const CLIENT_ID: &str = "NAPAS_SPOTIFY_CLIENT_ID";
/// Must be listed in the app's Redirect URIs on developer.spotify.com.
pub const REDIRECT_URI: &str = "http://127.0.0.1:8898/callback";
const LISTEN: &str = "127.0.0.1:8898";
const AUTHORIZE: &str = "https://accounts.spotify.com/authorize";
const TOKEN: &str = "https://accounts.spotify.com/api/token";
const API: &str = "https://api.spotify.com/v1";
const LRCLIB: &str = "https://lrclib.net/api/get";
const SCOPES: &str = "user-read-currently-playing user-read-playback-state user-modify-playback-state";
const KEYRING_SERVICE: &str = "napas-spotify";
const KEYRING_USER: &str = "refresh-token";
/// How long the browser sign-in may take.
const LOGIN_WAIT: Duration = Duration::from_secs(300);
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, thiserror::Error)]
pub enum SpotifyError {
    #[error("нет {CLIENT_ID} в .env")]
    MissingClientId,
    #[error("вход не выполнен")]
    NotSignedIn,
    #[error("вход отменён")]
    Denied,
    #[error("ответ входа от другой попытки")]
    State,
    #[error("истекло время входа")]
    LoginTimeout,
    #[error("порт 8898 занят")]
    Port,
    #[error("нет активного устройства: включите Spotify")]
    NoDevice,
    #[error("управление доступно только с Premium")]
    Premium,
    #[error("Spotify ответил {0}")]
    Status(u16),
    #[error("Spotify просит подождать {} с", .0.as_secs())]
    RateLimited(Duration),
    #[error("сеть: {0}")]
    Network(#[from] wreq::Error),
    #[error("ответ Spotify не разобран")]
    Parse,
    #[error("хранилище паролей Windows недоступно")]
    Keyring,
}

pub type Result<T> = std::result::Result<T, SpotifyError>;

#[derive(Clone, Copy, Debug)]
pub enum Command {
    Previous,
    Play,
    Pause,
    Next,
    /// Jump to this millisecond of the track.
    Seek(u32),
    /// Device volume, 0 to 100.
    Volume(u8),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NowPlaying {
    pub playing: bool,
    pub track: String,
    pub artist: String,
    pub album: String,
    /// Album cover around 300 px.
    pub cover: Option<String>,
    /// Position in the track when Spotify answered, and its length.
    pub progress_ms: u32,
    pub duration_ms: u32,
    /// The playing device's volume, 0 to 100; None when it cannot be changed.
    pub volume: Option<u8>,
}

/// Lyrics timed to the track: lines with the millisecond each one starts at.
pub type Lyrics = Vec<(u32, String)>;

pub struct Spotify {
    http: Client,
    client_id: String,
    access: Option<(Zeroizing<String>, Instant)>,
    refresh: Option<Zeroizing<String>>,
}

impl Spotify {
    /// Reads the client ID like the Telegram keys: the process environment,
    /// then `NAPAS_ENV_FILE`, `.env` in the working directory or near the binary.
    pub fn from_env() -> Result<Self> {
        Self::with_proxy(None)
    }

    /// Like `from_env`, but every request (sign-in, player, covers, lyrics) goes through
    /// `proxy` only: when it is down, Spotify stays offline instead of connecting directly.
    pub fn with_proxy(proxy: Option<&str>) -> Result<Self> {
        let client_id = env::var(CLIENT_ID)
            .ok()
            .or_else(|| dotenv_value(CLIENT_ID))
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_alphanumeric()))
            .ok_or(SpotifyError::MissingClientId)?;
        // No redirects: covers and lyrics come only from the hosts checked before the request.
        let mut builder = Client::builder().connect_timeout(TIMEOUT).redirect(wreq::redirect::Policy::none());
        builder = match proxy {
            // socks5h: names resolve at the proxy, so DNS does not leak the real address either.
            Some(proxy) => builder.proxy(wreq::Proxy::all(proxy.replacen("socks5://", "socks5h://", 1))?),
            None => builder.no_proxy(),
        };
        let http = builder.build()?;
        Ok(Self { http, client_id, access: None, refresh: None })
    }

    /// Takes the refresh token saved by an earlier sign-in.
    pub fn restore(&mut self) -> bool {
        self.refresh = load_refresh();
        self.refresh.is_some()
    }

    /// Browser sign-in: `open` shows the authorize page, the answer comes to
    /// [`REDIRECT_URI`].
    pub async fn login(&mut self, open: impl FnOnce(&str)) -> Result<()> {
        let listener = TcpListener::bind(LISTEN).await.map_err(|_| SpotifyError::Port)?;
        let verifier = Zeroizing::new(random_text(64));
        let state = random_text(16);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let mut url = url::Url::parse(AUTHORIZE).expect("constant URL");
        url.query_pairs_mut()
            .append_pair("client_id", &self.client_id)
            .append_pair("response_type", "code")
            .append_pair("redirect_uri", REDIRECT_URI)
            .append_pair("scope", SCOPES)
            .append_pair("state", &state)
            .append_pair("code_challenge_method", "S256")
            .append_pair("code_challenge", &challenge);
        open(url.as_str());
        let code = tokio::time::timeout(LOGIN_WAIT, callback(&listener, &state))
            .await
            .map_err(|_| SpotifyError::LoginTimeout)??;
        let body = form(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", REDIRECT_URI),
            ("client_id", &self.client_id),
            ("code_verifier", &verifier),
        ]);
        self.token(body).await
    }

    /// Forgets the account here and in the credential store.
    /// Forgets the tokens. An error means the refresh token is still in the OS keyring.
    pub fn logout(&mut self) -> Result<()> {
        self.access = None;
        self.refresh = None;
        if let Some(file) = vault_file()? {
            napas_core::vault::remove_secret(&file).map_err(|_| SpotifyError::Keyring)?;
        }
        match keyring_entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(SpotifyError::Keyring),
        }
    }

    pub async fn now_playing(&mut self) -> Result<Option<NowPlaying>> {
        // `/me/player` is `currently-playing` plus the device and its volume.
        let reply = self.api(Method::GET, "/me/player").await?;
        if reply.status() == StatusCode::NO_CONTENT {
            return Ok(None);
        }
        let bytes = read_body(check(reply).await?, 1 << 20).await?;
        let playing: Playing = sonic_rs::from_slice(&bytes).map_err(|_| SpotifyError::Parse)?;
        Ok(playing.into_now_playing())
    }

    pub async fn command(&mut self, command: Command) -> Result<()> {
        let (method, path) = match command {
            Command::Previous => (Method::POST, "/me/player/previous".to_owned()),
            Command::Play => (Method::PUT, "/me/player/play".to_owned()),
            Command::Pause => (Method::PUT, "/me/player/pause".to_owned()),
            Command::Next => (Method::POST, "/me/player/next".to_owned()),
            Command::Seek(ms) => (Method::PUT, format!("/me/player/seek?position_ms={ms}")),
            Command::Volume(percent) => (Method::PUT, format!("/me/player/volume?volume_percent={}", percent.min(100))),
        };
        check(self.api(method, &path).await?).await.map(drop)
    }

    /// Cover bytes from Spotify's image CDN.
    /// Timed lyrics from LRCLIB (lrclib.net, open, no key); None when it has
    /// none for this track. Sends the track's name, artist, album and length.
    pub async fn lyrics(&self, now: &NowPlaying) -> Result<Option<Lyrics>> {
        let first_artist = now.artist.split(", ").next().unwrap_or_default();
        let mut url = url::Url::parse(LRCLIB).map_err(|_| SpotifyError::Parse)?;
        url.query_pairs_mut()
            .append_pair("track_name", &now.track)
            .append_pair("artist_name", first_artist)
            .append_pair("album_name", &now.album)
            .append_pair("duration", &(now.duration_ms / 1000).to_string());
        let reply = self.http.get(url.as_str()).header("User-Agent", "Napas Client music").timeout(TIMEOUT).send().await?;
        if reply.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let bytes = read_body(check(reply).await?, 1 << 20).await?;
        let found: LrcLibReply = sonic_rs::from_slice(&bytes).map_err(|_| SpotifyError::Parse)?;
        Ok(found.synced_lyrics.as_deref().map(parse_lrc).filter(|lines| !lines.is_empty()))
    }

    pub async fn cover(&self, url: &str) -> Result<Vec<u8>> {
        if !url.starts_with("https://i.scdn.co/") {
            return Err(SpotifyError::Parse);
        }
        let reply = check(self.http.get(url).timeout(TIMEOUT).send().await?).await?;
        read_body(reply, 8 << 20).await
    }

    /// A 401 means the access token was refused before anything ran, so one retry with a
    /// refreshed token is safe for commands too.
    async fn api(&mut self, method: Method, path: &str) -> Result<wreq::Response> {
        let reply = self.api_once(method.clone(), path).await?;
        if reply.status() == StatusCode::UNAUTHORIZED {
            return self.api_once(method, path).await;
        }
        Ok(reply)
    }

    async fn api_once(&mut self, method: Method, path: &str) -> Result<wreq::Response> {
        let token = self.access_token().await?;
        let mut request = self.http.request(method.clone(), format!("{API}{path}")).bearer_auth(token.as_str()).timeout(TIMEOUT);
        if method != Method::GET {
            // Spotify answers 411 to a PUT or POST without a length.
            request = request.header("Content-Length", "0");
        }
        let reply = request.send().await?;
        if reply.status() == StatusCode::UNAUTHORIZED {
            self.access = None;
        }
        Ok(reply)
    }

    async fn access_token(&mut self) -> Result<Zeroizing<String>> {
        if let Some((token, until)) = &self.access
            && Instant::now() < *until
        {
            return Ok(token.clone());
        }
        let refresh = self.refresh.clone().ok_or(SpotifyError::NotSignedIn)?;
        let body = form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", &refresh),
            ("client_id", &self.client_id),
        ]);
        self.token(body).await?;
        self.access.as_ref().map(|(token, _)| token.clone()).ok_or(SpotifyError::NotSignedIn)
    }

    async fn token(&mut self, body: Zeroizing<String>) -> Result<()> {
        let reply = self
            .http
            .post(TOKEN)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(body.as_str().to_owned())
            .timeout(TIMEOUT)
            .send()
            .await?;
        if reply.status() == StatusCode::BAD_REQUEST {
            // Only a revoked or expired refresh token signs out; other 400s keep it for a retry.
            let text = read_body(reply, 16 * 1024).await.unwrap_or_default();
            if sonic_rs::from_slice::<TokenError>(&text).is_ok_and(|reply| reply.error == "invalid_grant") {
                let _ = self.logout();
                return Err(SpotifyError::NotSignedIn);
            }
            return Err(SpotifyError::Status(400));
        }
        let bytes = Zeroizing::new(read_body(check(reply).await?, 64 * 1024).await?);
        let reply: TokenReply = sonic_rs::from_slice(&bytes).map_err(|_| SpotifyError::Parse)?;
        // A minute early, so a request never carries a token that runs out on the way.
        let until = Instant::now() + Duration::from_secs(reply.expires_in.saturating_sub(60));
        self.access = Some((Zeroizing::new(reply.access_token), until));
        if let Some(refresh) = reply.refresh_token {
            // Kept before saving: Spotify has already revoked the old one, so a failed save must
            // not leave this session with it.
            let refresh = Zeroizing::new(refresh);
            self.refresh = Some(refresh.clone());
            match vault_file()? {
                Some(file) => napas_core::vault::save_secret(&file, refresh.as_bytes()).map_err(|_| SpotifyError::Keyring)?,
                None => keyring_entry()?.set_password(&refresh).map_err(|_| SpotifyError::Keyring)?,
            }
        }
        Ok(())
    }
}

/// Waits for the browser's redirect and answers it with a short page.
async fn callback(listener: &TcpListener, state: &str) -> Result<String> {
    loop {
        let Ok((mut socket, _)) = listener.accept().await else { continue };
        let mut buffer = vec![0; 8192];
        let mut len = 0;
        while len < buffer.len() && !buffer[..len].windows(4).any(|w| w == b"\r\n\r\n") {
            // A silent local client must not hold the only accept loop until LOGIN_WAIT.
            match tokio::time::timeout(Duration::from_secs(5), socket.read(&mut buffer[len..])).await {
                Ok(Ok(0) | Err(_)) | Err(_) => break,
                Ok(Ok(read)) => len += read,
            }
        }
        let request = String::from_utf8_lossy(&buffer[..len]);
        let target = request.split_whitespace().nth(1).unwrap_or_default();
        let result = parse_callback(target, state);
        let (status, text) = match &result {
            None => ("404 Not Found", "Не найдено"),
            // Not this attempt's redirect (an old tab or a stray request): the real one may still come.
            Some(Err(SpotifyError::State)) => ("400 Bad Request", "Ссылка входа устарела. Вернитесь в Napas."),
            Some(Ok(_)) => ("200 OK", "Вход в Spotify выполнен. Вернитесь в Napas, эту вкладку можно закрыть."),
            Some(Err(_)) => ("400 Bad Request", "Вход в Spotify не выполнен. Попробуйте ещё раз в Napas."),
        };
        let page = format!("<!doctype html><meta charset=utf-8><title>Napas</title><p style=\"font:16px sans-serif\">{text}");
        let reply = format!("HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len());
        let _ = socket.write_all(reply.as_bytes()).await;
        match result {
            None | Some(Err(SpotifyError::State)) => {}
            Some(result) => return result,
        }
    }
}

/// `None` for any other path (the browser also asks for a favicon).
fn parse_callback(target: &str, state: &str) -> Option<Result<String>> {
    let url = url::Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    if url.path() != "/callback" {
        return None;
    }
    let value = |key: &str| url.query_pairs().find(|(name, _)| name == key).map(|(_, value)| value.into_owned());
    Some(if value("state").as_deref() != Some(state) {
        Err(SpotifyError::State)
    } else if let Some(code) = value("code") {
        Ok(code)
    } else {
        Err(SpotifyError::Denied)
    })
}

/// Reads a reply body, refusing one past `limit` bytes (lrclib.net is a third-party server).
async fn read_body(reply: wreq::Response, limit: usize) -> Result<Vec<u8>> {
    use futures_util::TryStreamExt;
    let mut bytes = Vec::new();
    let mut stream = reply.bytes_stream();
    while let Some(chunk) = stream.try_next().await? {
        if chunk.len() > limit - bytes.len() {
            return Err(SpotifyError::Parse);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn check(reply: wreq::Response) -> Result<wreq::Response> {
    match reply.status().as_u16() {
        200..=299 => Ok(reply),
        401 => Err(SpotifyError::NotSignedIn),
        403 => Err(SpotifyError::Premium),
        404 => Err(SpotifyError::NoDevice),
        429 => {
            let wait = reply
                .headers()
                .get("retry-after")
                .and_then(|value| value.to_str().ok()?.trim().parse::<u64>().ok())
                .unwrap_or(5);
            Err(SpotifyError::RateLimited(Duration::from_secs(wait.clamp(1, 3600))))
        }
        status => Err(SpotifyError::Status(status)),
    }
}

fn form(pairs: &[(&str, &str)]) -> Zeroizing<String> {
    Zeroizing::new(url::form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish())
}

/// PKCE allows letters, digits and `-._~`; base64url of random bytes stays inside.
fn random_text(len: usize) -> String {
    let mut bytes = vec![0; len * 3 / 4 + 1];
    getrandom::fill(&mut bytes).expect("the OS random source");
    let mut text = URL_SAFE_NO_PAD.encode(bytes);
    text.truncate(len);
    text
}

/// Where the refresh token lives while the vault is open: set by the app (the profile root, as
/// Spotify is shared by every Persona). Unset, or in a process without a vault, the OS keyring is used.
static VAULT_FILE: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// Keeps the refresh token sealed at `file` inside the vault from now on.
pub fn seal_tokens_at(file: PathBuf) {
    *VAULT_FILE.write().unwrap_or_else(|poison| poison.into_inner()) = Some(file);
}

/// An error once the vault is locked: the token then has nowhere safe to go.
fn vault_file() -> Result<Option<PathBuf>> {
    let file = VAULT_FILE.read().unwrap_or_else(|poison| poison.into_inner());
    Ok(napas_core::vault::secret_file(file.as_deref()).map_err(|_| SpotifyError::Keyring)?.map(Into::into))
}

/// The saved refresh token; one left in the OS keyring moves into the vault.
fn load_refresh() -> Option<Zeroizing<String>> {
    let file = vault_file().ok()?;
    if let Some(file) = &file
        && let Some(secret) = napas_core::vault::load_secret(file).ok().flatten()
    {
        return String::from_utf8(secret.to_vec()).ok().map(Zeroizing::new);
    }
    let entry = keyring_entry().ok()?;
    let refresh = Zeroizing::new(entry.get_password().ok()?);
    if let Some(file) = &file
        && napas_core::vault::save_secret(file, refresh.as_bytes()).is_ok()
    {
        let _ = entry.delete_credential();
    }
    Some(refresh)
}

fn keyring_entry() -> Result<keyring::Entry> {
    keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER).map_err(|_| SpotifyError::Keyring)
}

fn dotenv_value(key: &str) -> Option<String> {
    let files: Vec<PathBuf> = match env::var_os("NAPAS_ENV_FILE") {
        Some(path) => vec![path.into()],
        None => {
            let near_binary = env::current_exe().ok().and_then(|exe| {
                exe.ancestors()
                    .find(|dir| dir.join("crates/napas-client/Cargo.toml").is_file())
                    .map(|dir| dir.join(".env"))
            });
            std::iter::once(PathBuf::from(".env")).chain(near_binary).collect()
        }
    };
    files.iter().find_map(|path| read_dotenv(path, key))
}

fn read_dotenv(path: &Path, key: &str) -> Option<String> {
    dotenvy::from_path_iter(path).ok()?.flatten().find(|(name, _)| name == key).map(|(_, value)| value)
}

#[derive(Deserialize)]
struct LrcLibReply {
    #[serde(rename = "syncedLyrics")]
    synced_lyrics: Option<String>,
}

/// `[mm:ss.xx] text` lines; a line may carry several stamps, the rest is skipped.
fn parse_lrc(text: &str) -> Lyrics {
    // A third-party file: many stamps on one long line would copy that line per stamp.
    const MAX_LINES: usize = 5_000;
    const MAX_TEXT: usize = 2 << 20;
    let mut lines = Vec::new();
    let mut kept = 0;
    for line in text.lines() {
        let mut rest = line.trim();
        let mut stamps = Vec::new();
        while let Some(tail) = rest.strip_prefix('[') {
            let Some((stamp, after)) = tail.split_once(']') else { break };
            let Some((minutes, seconds)) = stamp.split_once(':') else { break };
            let (Ok(minutes), Ok(seconds)) = (minutes.parse::<u32>(), seconds.parse::<f64>()) else { break };
            if !(0.0..3600.0).contains(&seconds) {
                break;
            }
            let Some(at) = minutes.checked_mul(60_000).and_then(|at| at.checked_add((seconds * 1000.0).round() as u32)) else { break };
            stamps.push(at);
            rest = after;
        }
        let words = rest.trim();
        for at in stamps {
            kept += words.len();
            if lines.len() == MAX_LINES || kept > MAX_TEXT {
                break;
            }
            lines.push((at, words.to_owned()));
        }
    }
    lines.sort_by_key(|(at, _)| *at);
    lines
}

#[derive(Deserialize)]
struct TokenError {
    error: String,
}

#[derive(Deserialize)]
struct TokenReply {
    access_token: String,
    expires_in: u64,
    refresh_token: Option<String>,
}

#[derive(Deserialize)]
struct Playing {
    #[serde(default)]
    is_playing: bool,
    #[serde(default)]
    progress_ms: u32,
    item: Option<Item>,
    device: Option<Device>,
}

#[derive(Deserialize)]
struct Device {
    volume_percent: Option<u8>,
    #[serde(default = "yes")]
    supports_volume: bool,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
struct Item {
    name: String,
    #[serde(default)]
    artists: Vec<Named>,
    album: Option<Album>,
    #[serde(default)]
    duration_ms: u32,
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

#[derive(Deserialize)]
struct Album {
    #[serde(default)]
    name: String,
    #[serde(default)]
    images: Vec<Image>,
}

#[derive(Deserialize)]
struct Image {
    url: String,
    width: Option<u32>,
}

impl Playing {
    fn into_now_playing(self) -> Option<NowPlaying> {
        // An ad or an episode without track data.
        let item = self.item?;
        let artist = item.artists.iter().map(|artist| artist.name.as_str()).collect::<Vec<_>>().join(", ");
        // Images come largest first; the smallest one of 128 px or more.
        let (album, images) = item.album.map(|album| (album.name, album.images)).unwrap_or_default();
        let cover = images
            .iter()
            .rev()
            .find(|image| image.width.is_none_or(|width| width >= 128))
            .or(images.first())
            .map(|image| image.url.clone());
        Some(NowPlaying {
            playing: self.is_playing,
            track: item.name,
            artist,
            album,
            cover,
            progress_ms: self.progress_ms,
            duration_ms: item.duration_ms,
            volume: self.device.filter(|device| device.supports_volume).and_then(|device| device.volume_percent),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_playing_track_and_picks_a_mid_size_cover() {
        let json = br#"{"is_playing":true,"item":{"name":"Ghoul","artists":[{"name":"Twinky"},{"name":"B"}],
            "album":{"images":[{"url":"https://i.scdn.co/640","width":640},{"url":"https://i.scdn.co/300","width":300},
            {"url":"https://i.scdn.co/64","width":64}]}},"device":{"volume_percent":40,"supports_volume":true}}"#;
        let playing: Playing = sonic_rs::from_slice(json).unwrap();
        assert_eq!(
            playing.into_now_playing(),
            Some(NowPlaying {
                playing: true,
                track: "Ghoul".into(),
                artist: "Twinky, B".into(),
                album: String::new(),
                cover: Some("https://i.scdn.co/300".into()),
                progress_ms: 0,
                duration_ms: 0,
                volume: Some(40),
            })
        );
        let ad: Playing = sonic_rs::from_slice(br#"{"is_playing":true,"item":null}"#).unwrap();
        assert_eq!(ad.into_now_playing(), None);
    }

    #[test]
    fn lrc_lines_are_timed_and_sorted() {
        let lines = parse_lrc("[ar:x]\n[00:12.50] second\n[00:01.00][01:00.00] first and again\n[00:05.00]\nnot a line");
        assert_eq!(
            lines,
            vec![
                (1_000, "first and again".into()),
                (5_000, String::new()),
                (12_500, "second".into()),
                (60_000, "first and again".into()),
            ]
        );
    }

    #[test]
    fn lrc_is_bounded_and_skips_bad_stamps() {
        let long = format!("{}{}", "[00:01]".repeat(10_000), "x".repeat(1_000));
        assert_eq!(parse_lrc(&long).len(), 2_097);
        assert!(parse_lrc("[00:NaN] a\n[00:inf] b\n[00:-1] c").is_empty());
    }

    #[test]
    fn callback_takes_the_code_only_with_the_right_state() {
        assert!(parse_callback("/favicon.ico", "s").is_none());
        assert_eq!(parse_callback("/callback?code=abc&state=s", "s").unwrap().unwrap(), "abc");
        assert!(matches!(parse_callback("/callback?code=abc&state=x", "s"), Some(Err(SpotifyError::State))));
        assert!(parse_callback("/callback?error=access_denied&state=s", "s").unwrap().is_err());
    }

    #[test]
    fn pkce_verifier_is_long_and_url_safe() {
        let text = random_text(64);
        assert_eq!(text.len(), 64);
        assert!(text.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'));
    }
}

#[cfg(test)]
mod reply_tests {
    use super::*;

    /// A real answer from a loopback server that says `head` and `body`.
    fn with_reply<T>(head: &str, body: Vec<u8>, use_it: impl AsyncFnOnce(wreq::Response) -> T) -> T {
        let head = format!("HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/", listener.local_addr().unwrap());
            let serve = async {
                let (mut stream, _) = listener.accept().await.unwrap();
                let _ = stream.read(&mut [0; 4096]).await;
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(&body).await;
                let _ = stream.shutdown().await;
            };
            let ask = async {
                let client = wreq::Client::builder().no_proxy().build().unwrap();
                use_it(client.get(url).send().await.unwrap()).await
            };
            tokio::join!(serve, ask).1
        })
    }

    fn refusal(head: &str) -> SpotifyError {
        with_reply(head, Vec::new(), async |reply| check(reply).await.err().expect("a refusal"))
    }

    #[test]
    fn refusals_say_what_the_user_can_do() {
        assert!(matches!(refusal("401 Unauthorized"), SpotifyError::NotSignedIn));
        assert!(matches!(refusal("403 Forbidden"), SpotifyError::Premium));
        assert!(matches!(refusal("404 Not Found"), SpotifyError::NoDevice));
        assert!(matches!(refusal("502 Bad Gateway"), SpotifyError::Status(502)));
    }

    #[test]
    fn retry_after_is_kept_within_an_hour() {
        let wait = |head: &str| match refusal(head) {
            SpotifyError::RateLimited(wait) => wait.as_secs(),
            other => panic!("{other}"),
        };
        assert_eq!(wait("429 Slow\r\nRetry-After: 30"), 30);
        assert_eq!(wait("429 Slow\r\nRetry-After: 0"), 1);
        assert_eq!(wait("429 Slow\r\nRetry-After: 999999"), 3600);
        assert_eq!(wait("429 Slow\r\nRetry-After: soon"), 5);
        assert_eq!(wait("429 Slow"), 5);
    }

    #[test]
    fn a_body_over_the_limit_is_refused() {
        let read = |limit| with_reply("200 OK", vec![7; 100], async move |reply| read_body(reply, limit).await);
        assert_eq!(read(100).unwrap().len(), 100);
        assert!(matches!(read(99), Err(SpotifyError::Parse)));
    }

    #[test]
    fn covers_come_only_from_spotify() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let spotify = Spotify {
            http: wreq::Client::new(),
            client_id: "test".into(),
            access: None,
            refresh: None,
        };
        for url in ["http://i.scdn.co/a", "https://i.scdn.co.evil.test/a", "https://127.0.0.1/a", "file:///c:/a"] {
            assert!(matches!(runtime.block_on(spotify.cover(url)), Err(SpotifyError::Parse)), "{url}");
        }
    }

    #[test]
    fn form_values_cannot_add_fields() {
        let body = form(&[("code", "a&grant_type=x"), ("name", "+ =")]);
        let pairs: Vec<_> = url::form_urlencoded::parse(body.as_bytes()).into_owned().collect();
        assert_eq!(pairs, [("code".into(), "a&grant_type=x".into()), ("name".into(), "+ =".into())]);
    }
}
