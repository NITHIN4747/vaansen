use thiserror::Error;

#[derive(Debug, Error)]
pub enum VisionError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("XDG portal error: {0}")]
    Portal(#[from] ashpd::Error),
    #[error("D-Bus error: {0}")]
    Dbus(#[from] zbus::Error),
    #[error("PipeWire error: {0}")]
    PipeWire(#[from] pipewire::Error),
    #[error("failed to serialize PipeWire SPA video pod")]
    SpaPodSerialize,
    #[error("invalid PipeWire SPA video pod")]
    SpaPodInvalid,
    #[error("invalid RGBA frame dimensions: {width}x{height} with {len} bytes")]
    InvalidFrame { width: u32, height: u32, len: usize },
    #[error("no PipeWire stream returned by ScreenCast portal")]
    NoStreamReturned,
}
