use thiserror::Error;

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("silero VAD error: {0}")]
    Silero(#[from] silero::Error),
    #[error("pipewire error: {0}")]
    PipeWire(#[from] pipewire::Error),
    #[error("failed to serialize pipewire SPA pod")]
    SpaPodSerialize,
    #[error("invalid pipewire SPA pod bytes")]
    SpaPodInvalid,
    #[error("audio capture thread failed to spawn: {0}")]
    ThreadSpawn(#[from] std::io::Error),
}
