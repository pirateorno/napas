use std::{num::NonZeroUsize, sync::Arc};

use tokio::sync::broadcast;

use crate::model::{EntityId, ReadState, ServiceId, UnifiedMessage};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionState {
    Connecting,
    Online,
    Offline,
}

#[derive(Clone, Debug)]
pub enum NapasEvent {
    ReadStateChanged(ReadState),
    Typing {
        channel: EntityId,
        user: EntityId,
        active: bool,
    },
    ConnectionChanged {
        service: ServiceId,
        state: ConnectionState,
    },
    MessageUpserted(Arc<UnifiedMessage>),
    MessageRemoved {
        message: EntityId,
        channel: EntityId,
    },
    SnapshotChanged {
        service: ServiceId,
    },
}

/// Lossy notifications. After `Lagged`, subscribers reload their current projection.
#[derive(Clone)]
pub struct EventBus {
    sender: broadcast::Sender<NapasEvent>,
}

impl EventBus {
    pub fn new(capacity: NonZeroUsize) -> Self {
        let (sender, _) = broadcast::channel(capacity.get());
        Self { sender }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<NapasEvent> {
        self.sender.subscribe()
    }

    pub fn publish(&self, event: NapasEvent) {
        let _ = self.sender.send(event);
    }
}
