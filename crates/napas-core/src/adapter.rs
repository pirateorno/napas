use std::{future::Future, pin::Pin};

use crate::{
    events::EventBus,
    model::{EntityId, ServiceId, StateSnapshot, UnifiedMessage},
};

pub type AdapterFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, AdapterError>> + Send + 'a>>;

#[derive(Debug, thiserror::Error)]
pub enum AdapterError {
    #[error("the adapter is offline")]
    Offline,
    #[error("the adapter does not support this operation")]
    Unsupported,
    #[error("the service request failed")]
    RequestFailed,
}

#[derive(Debug)]
pub enum ServiceAction {
    Acknowledge {
        channel: EntityId,
        through: EntityId,
    },
    SendMessage {
        channel: EntityId,
        body: String,
    },
    EditMessage {
        channel: EntityId,
        message: EntityId,
        body: String,
    },
    DeleteMessage {
        channel: EntityId,
        message: EntityId,
    },
}

pub enum ActionOutcome {
    Message(Box<UnifiedMessage>),
    Deleted,
    Acknowledged,
}

#[derive(Debug)]
pub struct ToolDescriptor {
    pub name: &'static str,
    pub description: &'static str,
    pub requires_confirmation: bool,
}

pub trait ServiceAdapter: Send {
    fn service(&self) -> ServiceId;
    fn connect(&mut self, events: EventBus) -> AdapterFuture<'_, ()>;
    fn disconnect(&mut self) -> AdapterFuture<'_, ()>;
    fn synchronize(&mut self) -> AdapterFuture<'_, StateSnapshot>;
    fn execute(&mut self, action: ServiceAction) -> AdapterFuture<'_, ActionOutcome>;

    fn tools(&self) -> &'static [ToolDescriptor] {
        &[]
    }
}
