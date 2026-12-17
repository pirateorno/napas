pub mod auth;
#[cfg(feature = "transport")]
mod device;
#[cfg(feature = "transport")]
pub mod fingerprint;
mod gateway;
pub mod local;
#[cfg(feature = "transport")]
mod login;
mod payload;
#[cfg(feature = "transport")]
mod rest;
#[cfg(feature = "transport")]
mod session;

#[cfg(feature = "transport")]
pub use gateway::GatewaySocket;
pub use gateway::{GatewayEvent, GatewaySession, Hello, ZlibStream, decode_gateway};
#[cfg(feature = "transport")]
pub use login::{
    AuthClient, READY_TIMEOUT, classify, verify_session, verify_session_with_diagnostics,
};
pub use payload::{
    DiscordChannel, DiscordMessage, DiscordUser, MessageDelete, MessageUpdate, Ready, ReadyGuild,
};
#[cfg(feature = "transport")]
pub use rest::DiscordClient;
#[cfg(feature = "transport")]
pub use session::{
    ConfiguredTransport, DEFAULT_PROFILE, SessionConfigError, SessionKeyring, TransportConfig,
};

#[cfg(feature = "transport")]
use napas_core::{
    adapter::{ActionOutcome, AdapterError, AdapterFuture, ServiceAction, ServiceAdapter},
    events::{ConnectionState, EventBus, NapasEvent},
    model::{EntityId, ServiceId, StateSnapshot, UnifiedUser},
};

#[derive(Debug, thiserror::Error)]
pub enum DiscordError {
    #[cfg(feature = "transport")]
    #[error(transparent)]
    SessionConfig(#[from] SessionConfigError),
    #[cfg(feature = "transport")]
    #[error("expected loopback REST and Gateway endpoints or explicitly enabled Discord endpoints")]
    InvalidTransport,
    #[cfg(feature = "transport")]
    #[error("Discord request failed")]
    Transport(#[from] wreq::Error),
    #[cfg(feature = "transport")]
    #[error("Discord returned HTTP {0}")]
    Http(wreq::StatusCode),
    #[cfg(feature = "transport")]
    #[error("Discord HTTP {status}, код API {code}")]
    Api { status: wreq::StatusCode, code: u64 },
    #[error("Discord response exceeds its configured size limit")]
    BodyLimit,
    #[cfg(feature = "transport")]
    #[error("Discord Gateway handshake timed out")]
    GatewayTimeout,
    #[error("Gateway compression stream is invalid")]
    Compression,
    #[error("Gateway heartbeat acknowledgement was not received")]
    MissingHeartbeatAck,
    #[cfg(feature = "transport")]
    #[error("Gateway event queue cannot accept the next event")]
    GatewayBackpressure,
    #[cfg(feature = "transport")]
    #[error("Discord rejected the session")]
    AuthenticationFailed,
    #[cfg(feature = "transport")]
    #[error("Gateway closed the connection before READY")]
    GatewayClosed,
    #[error("invalid Discord payload")]
    Json(#[from] sonic_rs::Error),
    #[error("invalid Discord Gateway READY payload")]
    InvalidReady {
        source: sonic_rs::Error,
        location: String,
    },
    #[error("unexpected Discord payload for the current operation")]
    UnexpectedPayload,
}

#[cfg(feature = "transport")]
pub struct DiscordAdapter {
    client: DiscordClient,
    online: Option<(EventBus, UnifiedUser)>,
}

#[cfg(feature = "transport")]
impl DiscordAdapter {
    pub fn new(client: DiscordClient) -> Self {
        Self {
            client,
            online: None,
        }
    }
}

#[cfg(feature = "transport")]
impl ServiceAdapter for DiscordAdapter {
    fn service(&self) -> ServiceId {
        ServiceId("discord".into())
    }

    /// Starts the REST session. Gateway subscription is a separate transport scaffold.
    fn connect(&mut self, events: EventBus) -> AdapterFuture<'_, ()> {
        Box::pin(async move {
            if self.online.is_some() {
                return Ok(());
            }
            let service = self.service();
            let remote = self
                .client
                .current_user()
                .await
                .map_err(|_| AdapterError::RequestFailed)?;
            let user = UnifiedUser {
                id: EntityId {
                    service: service.clone(),
                    remote: remote.id,
                },
                display_name: remote.global_name.unwrap_or(remote.username),
                avatar_url: None,
            };
            self.online = Some((events.clone(), user));
            events.publish(NapasEvent::ConnectionChanged {
                service,
                state: ConnectionState::Online,
            });
            Ok(())
        })
    }

    fn disconnect(&mut self) -> AdapterFuture<'_, ()> {
        Box::pin(async move {
            if let Some((events, _)) = self.online.take() {
                events.publish(NapasEvent::ConnectionChanged {
                    service: self.service(),
                    state: ConnectionState::Offline,
                });
            }
            Ok(())
        })
    }

    fn synchronize(&mut self) -> AdapterFuture<'_, StateSnapshot> {
        Box::pin(async move {
            let (_, user) = self.online.as_ref().ok_or(AdapterError::Offline)?;
            Ok(StateSnapshot {
                users: vec![user.clone()],
                ..StateSnapshot::default()
            })
        })
    }

    fn execute(&mut self, _action: ServiceAction) -> AdapterFuture<'_, ActionOutcome> {
        Box::pin(async { Err(AdapterError::Unsupported) })
    }
}
