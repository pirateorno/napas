use serde::Deserialize;
use sonic_rs::LazyValue;
#[cfg(feature = "transport")]
use tokio::{
    sync::mpsc,
    time::{self, Duration, Instant},
};
#[cfg(feature = "transport")]
use wreq::ws::{WebSocket, message::Message};

#[cfg(feature = "transport")]
use crate::{DiscordClient, rest::CONNECT_TIMEOUT};
use crate::{DiscordError, DiscordMessage, MessageDelete, MessageUpdate, Ready};

const MAX_GATEWAY_BYTES: usize = 16 * 1024 * 1024;

#[cfg(feature = "transport")]
pub struct GatewaySocket {
    socket: WebSocket,
    compressed: ZlibStream,
}

#[cfg(feature = "transport")]
impl GatewaySocket {
    /// Opens the configured Gateway transport.
    pub async fn open(client: &DiscordClient) -> Result<Self, DiscordError> {
        Self::open_at(client, &client.config.gateway_url).await
    }

    async fn open_at(client: &DiscordClient, url: &url::Url) -> Result<Self, DiscordError> {
        let socket = tokio::time::timeout(CONNECT_TIMEOUT, async {
            let mut request = client
                .transport
                .websocket(url.as_str())
                .max_message_size(MAX_GATEWAY_BYTES)
                .max_frame_size(MAX_GATEWAY_BYTES);
            if client.config.gateway_url.scheme() == "wss" {
                request = request
                    .header(wreq::header::ORIGIN, "https://discord.com")
                    .header(
                        wreq::header::ACCEPT_LANGUAGE,
                        crate::fingerprint::accept_language(),
                    )
                    .header(wreq::header::CACHE_CONTROL, "no-cache")
                    .header(wreq::header::PRAGMA, "no-cache");
                if !client.config.headers.contains_key(wreq::header::USER_AGENT) {
                    request =
                        request.header(wreq::header::USER_AGENT, crate::fingerprint::user_agent());
                }
            }
            request.send().await?.into_websocket().await
        })
        .await
        .map_err(|_| DiscordError::GatewayTimeout)??;
        Ok(Self {
            socket,
            compressed: ZlibStream::default(),
        })
    }

    pub async fn send(&mut self, packet: &sonic_rs::Value) -> Result<(), DiscordError> {
        let text = sonic_rs::to_string(packet)?;
        tokio::time::timeout(CONNECT_TIMEOUT, self.socket.send(Message::text(text)))
            .await
            .map_err(|_| DiscordError::GatewayTimeout)??;
        Ok(())
    }

    pub async fn receive(&mut self) -> Result<Option<GatewayEvent>, DiscordError> {
        while let Some(frame) = self.socket.recv().await {
            match frame? {
                Message::Text(text) => return decode_gateway(text.as_str().as_bytes()).map(Some),
                // Close 4004: authentication failed, the session was revoked.
                Message::Close(Some(frame)) if frame.code == 4004u16.into() => {
                    return Err(DiscordError::AuthenticationFailed);
                }
                // 4007 bad sequence, 4009 session timed out: Discord wants a fresh Identify.
                Message::Close(Some(frame)) if [4007u16, 4009].iter().any(|code| frame.code == (*code).into()) => {
                    return Ok(Some(GatewayEvent::InvalidSession { resumable: false }));
                }
                Message::Close(_) => return Ok(None),
                Message::Binary(bytes) => {
                    if let Some(packet) = self.compressed.push(&bytes)? {
                        return Ok(Some(packet));
                    }
                }
                Message::Ping(_) | Message::Pong(_) => {}
            }
        }
        Ok(None)
    }
}

#[derive(Deserialize)]
struct Envelope<'a> {
    op: u8,
    s: Option<u64>,
    t: Option<&'a str>,
    #[serde(borrow)]
    d: LazyValue<'a>,
}

pub enum GatewayEvent {
    Hello(Hello),
    Ready { sequence: u64, data: Ready },
    Message { sequence: u64, data: DiscordMessage },
    MessageUpdate { sequence: u64, data: MessageUpdate },
    MessageDelete { sequence: u64, data: MessageDelete },
    Resumed { sequence: u64 },
    InvalidSession { resumable: bool },
    Other { opcode: u8, sequence: Option<u64> },
}

#[derive(Deserialize)]
pub struct Hello {
    pub heartbeat_interval: u64,
}

/// One message the client cannot parse (a new system type, an unknown field shape) is skipped,
/// keeping its sequence for Resume; it must not stop the whole live connection.
fn skip_bad(sequence: u64, event: Result<GatewayEvent, sonic_rs::Error>) -> GatewayEvent {
    event.unwrap_or(GatewayEvent::Other { opcode: 0, sequence: Some(sequence) })
}

pub fn decode_gateway(payload: &[u8]) -> Result<GatewayEvent, DiscordError> {
    if payload.len() > MAX_GATEWAY_BYTES {
        return Err(DiscordError::BodyLimit);
    }
    let envelope: Envelope<'_> = sonic_rs::from_slice(payload)?;
    match (envelope.op, envelope.t) {
        (10, _) => {
            let hello: Hello = sonic_rs::from_str(envelope.d.as_raw_str())?;
            if !(1..=300_000).contains(&hello.heartbeat_interval) {
                return Err(DiscordError::UnexpectedPayload);
            }
            Ok(GatewayEvent::Hello(hello))
        }
        (0, Some("READY")) => {
            let sequence = envelope.s.ok_or(DiscordError::UnexpectedPayload)?;
            let raw = envelope.d.as_raw_str();
            let data = sonic_rs::from_str(raw).map_err(|source| {
                let mut location = String::from("READY");
                if let Some(offset) = ready_error_offset(raw, &source) {
                    ready_error_location(raw, offset, &mut location, 32);
                }
                DiscordError::InvalidReady { source, location }
            })?;
            Ok(GatewayEvent::Ready { sequence, data })
        }
        (0, Some("RESUMED")) => Ok(GatewayEvent::Resumed {
            sequence: envelope.s.ok_or(DiscordError::UnexpectedPayload)?,
        }),
        (0, Some("MESSAGE_CREATE")) => {
            let sequence = envelope.s.ok_or(DiscordError::UnexpectedPayload)?;
            Ok(skip_bad(sequence, sonic_rs::from_str(envelope.d.as_raw_str()).map(|data| GatewayEvent::Message { sequence, data })))
        }
        (0, Some("MESSAGE_UPDATE")) => {
            let sequence = envelope.s.ok_or(DiscordError::UnexpectedPayload)?;
            Ok(skip_bad(sequence, sonic_rs::from_str(envelope.d.as_raw_str()).map(|data| GatewayEvent::MessageUpdate { sequence, data })))
        }
        (0, Some("MESSAGE_DELETE")) => {
            let sequence = envelope.s.ok_or(DiscordError::UnexpectedPayload)?;
            Ok(skip_bad(sequence, sonic_rs::from_str(envelope.d.as_raw_str()).map(|data| GatewayEvent::MessageDelete { sequence, data })))
        }
        (9, _) => Ok(GatewayEvent::InvalidSession {
            resumable: sonic_rs::from_str(envelope.d.as_raw_str())?,
        }),
        (opcode, _) => Ok(GatewayEvent::Other {
            opcode,
            sequence: envelope.s,
        }),
    }
}

fn ready_error_offset(raw: &str, source: &sonic_rs::Error) -> Option<usize> {
    // Errors made by a Serde visitor can retain line/column without an offset.
    if source.offset() != 0 {
        return Some(source.offset());
    }
    let line = source.line().checked_sub(1)?;
    let column = source.column().checked_sub(1)?;
    let offset = raw
        .split_inclusive('\n')
        .take(line)
        .map(str::len)
        .sum::<usize>()
        + column;
    (offset <= raw.len()).then_some(offset)
}

fn ready_error_location(raw: &str, offset: usize, location: &mut String, depth: usize) {
    if depth == 0 {
        return;
    }
    // Lazy values borrow slices from the input. Only descend into the value that
    // contains the decoder offset, and never copy that value into the diagnostic.
    let relative_offset = |value: &str| {
        let relative =
            offset.checked_sub((value.as_ptr() as usize).checked_sub(raw.as_ptr() as usize)?)?;
        // Some visitors fail after consuming the full value.
        (relative <= value.len()).then_some(relative)
    };
    match raw.as_bytes().first() {
        Some(b'{') => {
            for (key, value) in sonic_rs::to_object_iter(raw).map_while(Result::ok) {
                let value = value.as_raw_str();
                if let Some(relative) = relative_offset(value) {
                    location.push('.');
                    location.push_str(ready_field(&key));
                    ready_error_location(value, relative, location, depth - 1);
                    return;
                }
            }
        }
        Some(b'[') => {
            for (index, value) in sonic_rs::to_array_iter(raw)
                .map_while(Result::ok)
                .enumerate()
            {
                let value = value.as_raw_str();
                if let Some(relative) = relative_offset(value) {
                    location.push_str(&format!("[{index}]"));
                    ready_error_location(value, relative, location, depth - 1);
                    return;
                }
            }
        }
        _ => {}
    }
}

fn ready_field(key: &str) -> &str {
    // Object keys may also carry account data. Only include known schema fields.
    match key {
        "v" | "user" | "guilds" | "session_id" | "resume_gateway_url" | "guild_folders"
        | "user_settings" | "private_channels" | "users" | "relationships" | "presences"
        | "merged_presences" | "read_state" | "messages" | "id" | "username" | "global_name"
        | "bot" | "type" | "name" | "guild_id" | "parent_id" | "position" | "topic"
        | "recipients" | "icon" | "properties" | "unavailable" | "channels" | "color"
        | "guild_ids" | "user_id" | "status" | "custom_status" | "activities" | "friends"
        | "text" | "state" | "entries" | "read_state_type" | "last_message_id" | "unread_count"
        | "mention_count" | "badge_count" | "channel_id" | "author" | "content" | "timestamp"
        | "timestamp_ms" | "attachments" | "filename" | "url" | "content_type" | "size"
        | "description" | "proxy_url" | "width" | "height" | "duration_secs" | "waveform"
        | "ephemeral" | "flags" => key,
        _ => "<field>",
    }
}

pub struct ZlibStream {
    decoder: flate2::Decompress,
    pending: Vec<u8>,
}

impl Default for ZlibStream {
    fn default() -> Self {
        Self {
            decoder: flate2::Decompress::new(true),
            pending: Vec::new(),
        }
    }
}

impl ZlibStream {
    pub fn push(&mut self, bytes: &[u8]) -> Result<Option<GatewayEvent>, DiscordError> {
        if bytes.len() > MAX_GATEWAY_BYTES - self.pending.len() {
            return Err(DiscordError::BodyLimit);
        }
        self.pending.extend_from_slice(bytes);
        if !self.pending.ends_with(&[0, 0, 255, 255]) {
            return Ok(None);
        }
        let mut plain = Vec::new();
        let mut unread = self.pending.as_slice();
        let mut output = [0; 8192];
        loop {
            let (before_in, before_out) = (self.decoder.total_in(), self.decoder.total_out());
            self.decoder
                .decompress(unread, &mut output, flate2::FlushDecompress::Sync)
                .map_err(|_| DiscordError::Compression)?;
            let consumed = (self.decoder.total_in() - before_in) as usize;
            let written = (self.decoder.total_out() - before_out) as usize;
            if written > MAX_GATEWAY_BYTES - plain.len() {
                return Err(DiscordError::BodyLimit);
            }
            plain.extend_from_slice(&output[..written]);
            unread = &unread[consumed..];
            if unread.is_empty() && written < output.len() {
                break;
            }
            if consumed == 0 && written == 0 {
                return Err(DiscordError::Compression);
            }
        }
        self.pending.clear();
        decode_gateway(&plain).map(Some)
    }
}

#[derive(Default)]
pub struct GatewaySession {
    session_id: Option<String>,
    /// Where READY said to resume; checked against `wss://*.discord.gg` before use.
    resume_url: Option<String>,
    sequence: Option<u64>,
    awaiting_ack: bool,
}

impl GatewaySession {
    pub fn start(&mut self, identify: &sonic_rs::Value) -> sonic_rs::Value {
        self.awaiting_ack = false;
        match (&self.session_id, self.sequence) {
            (Some(id), Some(sequence)) => {
                use sonic_rs::{JsonValueMutTrait, JsonValueTrait};
                let mut packet = sonic_rs::json!({
                    "op": 6, "d": {"session_id": id, "seq": sequence}
                });
                if let Some(token) = identify
                    .get("d")
                    .and_then(|data| data.get("token"))
                    .and_then(|token| token.as_str())
                {
                    packet
                        .get_mut("d")
                        .and_then(|data| data.as_object_mut())
                        .expect("resume data is an object")
                        .insert("token", sonic_rs::Value::from(token));
                }
                packet
            }
            _ => identify.clone(),
        }
    }

    pub fn observe(&mut self, event: &GatewayEvent) {
        match event {
            GatewayEvent::Ready { sequence, data } => {
                self.session_id = Some(data.session_id.clone());
                self.sequence = Some(*sequence);
                self.resume_url = Some(data.resume_gateway_url.clone());
            }
            GatewayEvent::Message { sequence, .. }
            | GatewayEvent::MessageUpdate { sequence, .. }
            | GatewayEvent::MessageDelete { sequence, .. }
            | GatewayEvent::Resumed { sequence } => self.sequence = Some(*sequence),
            GatewayEvent::Other {
                opcode: 0,
                sequence,
            } if sequence.is_some() => self.sequence = *sequence,
            GatewayEvent::Other { opcode: 11, .. } => self.awaiting_ack = false,
            GatewayEvent::InvalidSession { resumable: false } => *self = Self::default(),
            _ => {}
        }
    }

    pub fn heartbeat(&mut self) -> Result<sonic_rs::Value, DiscordError> {
        if self.awaiting_ack {
            return Err(DiscordError::MissingHeartbeatAck);
        }
        Ok(self.server_requested_heartbeat())
    }

    fn server_requested_heartbeat(&mut self) -> sonic_rs::Value {
        self.awaiting_ack = true;
        sonic_rs::json!({"op": 1, "d": self.sequence})
    }
}

#[cfg(feature = "transport")]
impl DiscordClient {
    /// Drives the Gateway. Drop the receiver to stop it.
    pub async fn run_gateway(
        &self,
        output: mpsc::Sender<GatewayEvent>,
    ) -> Result<(), DiscordError> {
        let mut session = GatewaySession::default();
        let mut delay = Duration::from_secs(1);
        loop {
            let started = Instant::now();
            let result = tokio::select! {
                _ = output.closed() => return Ok(()),
                result = self.gateway_connection(&mut session, &output) => result,
            };
            match result {
                Ok(())
                | Err(
                    DiscordError::Transport(_)
                    | DiscordError::MissingHeartbeatAck
                    | DiscordError::GatewayTimeout,
                ) => {}
                Err(error) => return Err(error),
            }
            if started.elapsed() >= Duration::from_secs(30) {
                delay = Duration::from_secs(1);
            }
            tokio::select! {
                _ = output.closed() => return Ok(()),
                _ = time::sleep(delay) => {},
            }
            delay = (delay * 2).min(Duration::from_secs(30));
        }
    }

    /// Identifies once and waits for READY. A socket opening is not authentication success.
    /// The caller bounds the wait.
    pub async fn await_ready(&self) -> Result<Ready, DiscordError> {
        let mut session = GatewaySession::default();
        let mut gateway = GatewaySocket::open(self).await?;
        let hello = time::timeout(CONNECT_TIMEOUT, gateway.receive())
            .await
            .map_err(|_| DiscordError::GatewayTimeout)??;
        let Some(GatewayEvent::Hello(hello)) = hello else {
            return Err(DiscordError::UnexpectedPayload);
        };
        let interval = Duration::from_millis(hello.heartbeat_interval);
        let mut timer = time::interval_at(Instant::now() + interval / 2, interval);
        timer.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
        gateway.send(&session.start(&self.config.identify)).await?;
        loop {
            tokio::select! {
                _ = timer.tick() => gateway.send(&session.heartbeat()?).await?,
                event = gateway.receive() => {
                    let Some(event) = event? else { return Err(DiscordError::GatewayClosed); };
                    session.observe(&event);
                    match event {
                        GatewayEvent::Ready { data, .. } => return Ok(data),
                        GatewayEvent::Other { opcode: 1, .. } => {
                            gateway.send(&session.server_requested_heartbeat()).await?;
                        }
                        // Revocation is only HTTP 401 or close 4004; this is not one.
                        GatewayEvent::InvalidSession { .. } | GatewayEvent::Other { opcode: 7, .. } => {
                            return Err(DiscordError::GatewayClosed);
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    async fn gateway_connection(
        &self,
        session: &mut GatewaySession,
        output: &mpsc::Sender<GatewayEvent>,
    ) -> Result<(), DiscordError> {
        // A Resume goes to READY's resume URL, with the configured query (version, encoding).
        let resume = session
            .resume_url
            .as_deref()
            .filter(|_| session.session_id.is_some() && self.config.gateway_url.scheme() == "wss")
            .and_then(|url| url::Url::parse(url).ok())
            .filter(crate::session::discord_gateway);
        let mut gateway = match resume {
            Some(mut url) => {
                url.set_query(self.config.gateway_url.query());
                GatewaySocket::open_at(self, &url).await?
            }
            None => GatewaySocket::open(self).await?,
        };
        let hello = time::timeout(CONNECT_TIMEOUT, gateway.receive())
            .await
            .map_err(|_| DiscordError::GatewayTimeout)??;
        let hello = match hello {
            Some(GatewayEvent::Hello(hello)) => hello,
            // Closed before HELLO: the caller connects again.
            None => return Ok(()),
            Some(event @ GatewayEvent::InvalidSession { .. }) => {
                session.observe(&event);
                return Ok(());
            }
            Some(_) => return Err(DiscordError::UnexpectedPayload),
        };
        let interval = Duration::from_millis(hello.heartbeat_interval);
        let mut timer = time::interval_at(Instant::now() + interval / 2, interval);
        timer.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
        gateway.send(&session.start(&self.config.identify)).await?;
        loop {
            tokio::select! {
                _ = timer.tick() => gateway.send(&session.heartbeat()?).await?,
                event = gateway.receive() => {
                    let Some(event) = event? else { return Ok(()); };
                    match &event {
                        GatewayEvent::Other { opcode: 1, .. } => {
                            gateway.send(&session.server_requested_heartbeat()).await?;
                        }
                        GatewayEvent::Other { opcode: 7, .. } | GatewayEvent::InvalidSession { .. } => {
                            session.observe(&event);
                            return Ok(());
                        }
                        GatewayEvent::Ready { .. } | GatewayEvent::Message { .. } | GatewayEvent::MessageUpdate { .. } | GatewayEvent::MessageDelete { .. } | GatewayEvent::Resumed { .. } => {
                            // Resume from the last delivered event if the consumer stalls.
                            deliver_event(session, output, event, interval).await?;
                        }
                        _ => session.observe(&event),
                    }
                }
            }
        }
    }
}

#[cfg(feature = "transport")]
async fn deliver_event(
    session: &mut GatewaySession,
    output: &mpsc::Sender<GatewayEvent>,
    event: GatewayEvent,
    timeout: Duration,
) -> Result<(), DiscordError> {
    if let Ok(permit) = time::timeout(timeout, output.reserve())
        .await
        .map_err(|_| DiscordError::GatewayTimeout)?
    {
        session.observe(&event);
        permit.send(event);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "transport")]
    #[tokio::test]
    async fn saturated_gateway_queue_keeps_resume_cursor_until_delivery() {
        let (output, mut receiver) = mpsc::channel(1);
        let mut session = GatewaySession::default();
        let deleted = |sequence| GatewayEvent::MessageDelete {
            sequence,
            data: sonic_rs::from_str(r#"{"id":"1","channel_id":"2"}"#).unwrap(),
        };
        deliver_event(&mut session, &output, deleted(7), Duration::ZERO)
            .await
            .unwrap();
        assert!(matches!(
            deliver_event(&mut session, &output, deleted(8), Duration::ZERO).await,
            Err(DiscordError::GatewayTimeout)
        ));
        assert_eq!(session.sequence, Some(7));
        assert!(matches!(
            receiver.try_recv(),
            Ok(GatewayEvent::MessageDelete { sequence: 7, .. })
        ));
        deliver_event(&mut session, &output, deleted(8), Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(session.sequence, Some(8));
    }

    #[test]
    fn decodes_ready_with_unavailable_guilds() {
        let payload = br#"{"op":0,"s":7,"t":"READY","d":{
            "v":10,"user":{"id":"42","username":"fixture"},
            "guilds":[{"id":"123","unavailable":true}],
            "session_id":"example","resume_gateway_url":"wss://gateway.discord.gg",
            "application":{"id":"99","flags":0}
        }}"#;
        let GatewayEvent::Ready { sequence, data } = decode_gateway(payload).unwrap() else {
            panic!("expected READY");
        };
        assert_eq!(sequence, 7);
        assert_eq!(data.user.id, "42");
        assert!(data.guilds[0].unavailable);
    }

    #[test]
    fn handles_control_events_and_rejects_an_incomplete_ready() {
        assert!(matches!(
            decode_gateway(br#"{"op":11,"d":null,"s":null,"t":null}"#).unwrap(),
            GatewayEvent::Other {
                opcode: 11,
                sequence: None
            }
        ));
        assert!(decode_gateway(br#"{"op":0,"t":"READY","d":{}}"#).is_err());
        assert!(matches!(
            decode_gateway(br#"{"op":0,"s":9,"t":"MESSAGE_CREATE","d":{"id":"1"}}"#).unwrap(),
            GatewayEvent::Other { opcode: 0, sequence: Some(9) }
        ));
    }

    #[test]
    fn ready_type_error_reports_the_field_without_its_value() {
        let payload = br#"{"op":0,"s":1,"t":"READY","d":{
            "user":{"id":"1","username":"fixture"},
            "session_id":"example","resume_gateway_url":"wss://gateway.discord.gg",
            "guilds":[{"id":"2","channels":[{"id":"3","type":"unexpected-value"}]}]
        }}"#;
        let Err(DiscordError::InvalidReady { location, .. }) = decode_gateway(payload) else {
            panic!("expected a READY decoding error");
        };
        assert_eq!(location, "READY.guilds[0].channels[0].type");
    }
}
