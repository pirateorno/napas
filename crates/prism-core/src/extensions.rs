use crate::{
    adapter::{AdapterFuture, ServiceAdapter},
    events::EventBus,
    model::UnifiedAudioTrack,
};

pub trait AudioEngine: Send {
    fn play(&mut self, track: UnifiedAudioTrack) -> AdapterFuture<'_, ()>;
    fn spectrum(&self) -> &[f32];
}

pub trait McpRegistry {
    fn register(&mut self, adapter: &dyn ServiceAdapter);
}

pub trait SyncEngine: Send {
    fn synchronize(&mut self) -> AdapterFuture<'_, ()>;
}

pub trait PluginHost: Send {
    fn start(&mut self, events: EventBus) -> AdapterFuture<'_, ()>;
}
