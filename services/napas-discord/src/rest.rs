use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Weak},
    time::Duration,
};

use serde::{Deserialize, de::DeserializeOwned};
use tokio::{sync::Mutex, time::Instant};
use wreq::{
    Client, Method, Response, StatusCode,
    header::{CONTENT_TYPE, HeaderMap},
};

use crate::{
    ConfiguredTransport, DiscordChannel, DiscordError, DiscordMessage, DiscordUser,
    TransportConfig, device, fingerprint,
};

/// The longest a request waits out a rate limit before failing with HTTP 429.
const MAX_RATE_WAIT: Duration = Duration::from_secs(30);
const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;
const MAX_RETRIES: usize = 3;
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Deserialize)]
pub struct DiscordGuild {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
}

#[derive(Clone)]
pub struct DiscordClient {
    pub(crate) transport: Client,
    pub(crate) config: Arc<TransportConfig>,
    allow_discord_remote: bool,
    cookies: Arc<device::Device>,
    limits: Arc<Mutex<RateLimits>>,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
enum RouteKind {
    CurrentUser,
    Guilds,
    GuildChannels,
    History,
    SendMessage,
    EditMessage,
    DeleteMessage,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct Route {
    kind: RouteKind,
    major: u64,
}

#[derive(Debug, Hash, PartialEq, Eq)]
enum Bucket {
    Learned(String),
    Route(RouteKind),
}

#[derive(Default)]
struct RateLimits {
    global_until: Option<Instant>,
    bucket_ids: HashMap<RouteKind, String>,
    blocked: HashMap<(Bucket, u64), Instant>,
    queues: HashMap<Route, Weak<Mutex<()>>>,
}

impl RateLimits {
    fn queue(&mut self, route: Route) -> Arc<Mutex<()>> {
        self.queues.retain(|_, queue| queue.strong_count() > 0);
        if let Some(queue) = self.queues.get(&route).and_then(Weak::upgrade) {
            return queue;
        }
        let queue = Arc::new(Mutex::new(()));
        self.queues.insert(route, Arc::downgrade(&queue));
        queue
    }

    fn key(&self, route: Route) -> (Bucket, u64) {
        let bucket = self
            .bucket_ids
            .get(&route.kind)
            .cloned()
            .map(Bucket::Learned)
            .unwrap_or(Bucket::Route(route.kind));
        (bucket, route.major)
    }

    fn deadline(&self, route: Route) -> Option<Instant> {
        self.global_until
            .into_iter()
            .chain(self.blocked.get(&self.key(route)).copied())
            .max()
    }

    fn observe(&mut self, route: Route, headers: &HeaderMap, now: Instant) {
        self.blocked.retain(|_, deadline| *deadline > now);
        if let Some(bucket) = header(headers, "x-ratelimit-bucket") {
            self.bucket_ids.insert(route.kind, bucket.to_owned());
        }
        if header(headers, "x-ratelimit-remaining") == Some("0")
            && let Some(duration) = seconds(headers, "x-ratelimit-reset-after")
        {
            self.block(route, false, now, duration);
        }
    }

    fn block(&mut self, route: Route, global: bool, now: Instant, delay: Duration) {
        let Some(deadline) = now.checked_add(delay) else {
            return;
        };
        if global {
            self.global_until = Some(
                self.global_until
                    .map_or(deadline, |previous| previous.max(deadline)),
            );
        } else {
            self.blocked
                .entry(self.key(route))
                .and_modify(|previous| *previous = (*previous).max(deadline))
                .or_insert(deadline);
        }
    }
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

fn seconds(headers: &HeaderMap, name: &str) -> Option<Duration> {
    Duration::try_from_secs_f64(header(headers, name)?.parse().ok()?).ok()
}

#[derive(Deserialize)]
struct RetryPayload {
    retry_after: f64,
    #[serde(default)]
    global: bool,
}

impl DiscordClient {
    pub fn from_env_file(path: impl AsRef<Path>) -> Result<Self, DiscordError> {
        Self::new(TransportConfig::from_env_file(path)?)
    }

    pub fn new(config: impl Into<ConfiguredTransport>) -> Result<Self, DiscordError> {
        let config = config.into();
        let (builder, cookies) = (config.http()?, config.device());
        let (config, allow_discord_remote) = config.into_validated_with_policy()?;
        let transport = builder.default_headers(config.headers.clone()).build()?;
        Ok(Self {
            transport,
            config: Arc::new(config),
            allow_discord_remote,
            cookies,
            limits: Arc::default(),
        })
    }

    pub async fn current_user(&self) -> Result<DiscordUser, DiscordError> {
        self.request(RouteKind::CurrentUser, 0, Method::GET, "/users/@me", None)
            .await
    }

    /// Returns one page of the current account's guilds.
    pub async fn guilds(&self, before: Option<u64>) -> Result<Vec<DiscordGuild>, DiscordError> {
        let mut path = "/users/@me/guilds?limit=200".to_owned();
        if let Some(id) = before {
            path.push_str(&format!("&before={id}"));
        }
        self.request(RouteKind::Guilds, 0, Method::GET, &path, None)
            .await
    }

    pub async fn guild_channels(&self, guild: u64) -> Result<Vec<DiscordChannel>, DiscordError> {
        self.request(
            RouteKind::GuildChannels,
            guild,
            Method::GET,
            &format!("/guilds/{guild}/channels"),
            None,
        )
        .await
    }

    pub async fn messages(
        &self,
        channel: u64,
        before: Option<u64>,
        limit: u8,
    ) -> Result<Vec<DiscordMessage>, DiscordError> {
        let limit = limit.clamp(1, 100);
        let mut path = format!("/channels/{channel}/messages?limit={limit}");
        if let Some(id) = before {
            path.push_str(&format!("&before={id}"));
        }
        self.request(RouteKind::History, channel, Method::GET, &path, None)
            .await
    }

    pub async fn send_message(
        &self,
        channel: u64,
        content: &str,
    ) -> Result<DiscordMessage, DiscordError> {
        self.send_chat_message(channel, content, None).await
    }

    pub async fn send_chat_message(
        &self,
        channel: u64,
        content: &str,
        reply_to: Option<u64>,
    ) -> Result<DiscordMessage, DiscordError> {
        use sonic_rs::{JsonValueMutTrait, json};
        let mut body =
            json!({"content": content, "allowed_mentions": {"parse": [], "replied_user": false}});
        if let Some(id) = reply_to {
            body.as_object_mut()
                .expect("message body is an object")
                .insert(
                    "message_reference",
                    json!({"message_id": id.to_string(), "channel_id": channel.to_string()}),
                );
        }
        self.request(
            RouteKind::SendMessage,
            channel,
            Method::POST,
            &format!("/channels/{channel}/messages"),
            Some(sonic_rs::to_string(&body)?),
        )
        .await
    }

    pub async fn edit_message(
        &self,
        channel: u64,
        message: u64,
        content: &str,
    ) -> Result<DiscordMessage, DiscordError> {
        let body = sonic_rs::json!({"content": content, "allowed_mentions": {"parse": []}});
        self.request(
            RouteKind::EditMessage,
            channel,
            Method::PATCH,
            &format!("/channels/{channel}/messages/{message}"),
            Some(sonic_rs::to_string(&body)?),
        )
        .await
    }

    pub async fn delete_message(&self, channel: u64, message: u64) -> Result<(), DiscordError> {
        self.request(
            RouteKind::DeleteMessage,
            channel,
            Method::DELETE,
            &format!("/channels/{channel}/messages/{message}"),
            None,
        )
        .await
    }

    pub fn endpoint_profile(&self) -> String {
        let url = &self.config.rest_url;
        format!(
            "{}-{}",
            url.host_str()
                .unwrap_or_default()
                .replace([':', '[', ']'], "_"),
            url.port_or_known_default().unwrap_or_default()
        )
    }

    async fn request<T: DeserializeOwned>(
        &self,
        kind: RouteKind,
        major: u64,
        method: Method,
        path: &str,
        body: Option<String>,
    ) -> Result<T, DiscordError> {
        let route = Route { kind, major };
        // Preserve arrival order within a route, including during 429 retries.
        let queue = self.limits.lock().await.queue(route);
        let _queued = queue.lock().await;
        for attempt in 0..=MAX_RETRIES {
            // The shared limits are held only to read or update them, never across the network:
            // order within the route comes from `queue`, and an unknown shared bucket answers 429.
            loop {
                let limits = self.limits.lock().await;
                match limits
                    .deadline(route)
                    .filter(|deadline| *deadline > Instant::now())
                {
                    // A long block (Retry-After of minutes or hours) fails fast instead of
                    // parking the caller's worker thread; the route stays blocked until then.
                    Some(deadline) if deadline > Instant::now() + MAX_RATE_WAIT => {
                        return Err(DiscordError::Http(StatusCode::TOO_MANY_REQUESTS));
                    }
                    Some(deadline) => {
                        drop(limits);
                        tokio::time::sleep_until(deadline).await;
                    }
                    None => break,
                }
            }
            let url = self
                .config
                .rest_url
                .join(path.trim_start_matches('/'))
                .map_err(|_| DiscordError::InvalidTransport)?;
            let mut request = self
                .transport
                .request(method.clone(), url.as_str())
                // Connecting has its own 10 s limit; up to 8 MiB of history needs longer.
                .timeout(REQUEST_TIMEOUT);
            if self.allow_discord_remote {
                let mut desktop = self.config.headers.clone();
                fingerprint::apply_desktop_headers(
                    &mut desktop,
                    "https://discord.com/channels/@me",
                    None,
                );
                self.cookies.apply(&url, &mut desktop);
                for (name, value) in &desktop {
                    if !self.config.headers.contains_key(name) {
                        request = request.header(name, value.clone());
                    }
                }
            }
            let response = match &body {
                Some(body) => request
                    .header(CONTENT_TYPE, "application/json")
                    .body(body.clone()),
                None => request,
            }
            .send()
            .await?;
            if self.allow_discord_remote {
                self.cookies.observe(&url, response.headers());
            }
            let now = Instant::now();
            let status = response.status();
            let mut limits = self.limits.lock().await;
            limits.observe(route, response.headers(), now);
            if status == StatusCode::TOO_MANY_REQUESTS {
                let global_header = header(response.headers(), "x-ratelimit-global")
                    == Some("true")
                    || header(response.headers(), "x-ratelimit-scope") == Some("global");
                let retry_header = seconds(response.headers(), "retry-after")
                    .max(seconds(response.headers(), "x-ratelimit-reset-after"));
                // Only "global" in this body tells other routes to wait, so they stay held while
                // it is read; a short cap keeps a slow 429 from parking every route.
                let payload = tokio::time::timeout(Duration::from_secs(2), read_body(response, 16 * 1024))
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .and_then(|bytes| sonic_rs::from_slice::<RetryPayload>(&bytes).ok());
                let delay = retry_header
                    .max(
                        payload
                            .as_ref()
                            .and_then(|value| Duration::try_from_secs_f64(value.retry_after).ok()),
                    )
                    .unwrap_or(Duration::from_secs(1))
                    .max(Duration::from_millis(50));
                limits.block(
                    route,
                    global_header || payload.is_some_and(|value| value.global),
                    now,
                    delay,
                );
                if attempt < MAX_RETRIES && delay <= MAX_RATE_WAIT {
                    continue;
                }
                return Err(DiscordError::Http(status));
            }
            drop(limits);
            if !status.is_success() {
                if matches!(
                    kind,
                    RouteKind::History
                        | RouteKind::SendMessage
                        | RouteKind::EditMessage
                        | RouteKind::DeleteMessage
                ) {
                    #[derive(Deserialize)]
                    struct ApiError {
                        code: u64,
                    }
                    if let Ok(body) = read_body(response, 16 * 1024).await
                        && let Ok(error) = sonic_rs::from_slice::<ApiError>(&body)
                    {
                        return Err(DiscordError::Api {
                            status,
                            code: error.code,
                        });
                    }
                }
                return Err(DiscordError::Http(status));
            }
            if status == StatusCode::NO_CONTENT {
                return Ok(sonic_rs::from_str("null")?);
            }
            return Ok(sonic_rs::from_slice(
                &read_body(response, MAX_BODY_BYTES).await?,
            )?);
        }
        unreachable!("the bounded loop returns on its final attempt")
    }
}

pub(crate) async fn read_body(response: Response, limit: usize) -> Result<Vec<u8>, DiscordError> {
    let mut bytes = Vec::new();
    use futures_util::TryStreamExt;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.try_next().await? {
        if chunk.len() > limit - bytes.len() {
            return Err(DiscordError::BodyLimit);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_learned_buckets_by_major_parameter_and_applies_global_limits() {
        let mut limits = RateLimits::default();
        let now = Instant::now();
        let history = Route {
            kind: RouteKind::History,
            major: 10,
        };
        let send = Route {
            kind: RouteKind::SendMessage,
            major: 10,
        };
        let other_channel = Route {
            kind: RouteKind::History,
            major: 20,
        };
        let mut headers = HeaderMap::new();
        headers.insert("x-ratelimit-bucket", "example".parse().unwrap());
        limits.observe(send, &headers, now);
        headers.insert("x-ratelimit-remaining", "0".parse().unwrap());
        headers.insert("x-ratelimit-reset-after", "0.5".parse().unwrap());
        limits.observe(history, &headers, now);
        assert_eq!(
            limits.deadline(send),
            Some(now + Duration::from_millis(500))
        );
        assert!(limits.deadline(other_channel).is_none());
        limits.block(history, true, now, Duration::from_secs(2));
        assert_eq!(
            limits.deadline(other_channel),
            Some(now + Duration::from_secs(2))
        );
    }
}
