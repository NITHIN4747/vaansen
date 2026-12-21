use thiserror::Error;

#[derive(Debug, Error)]
pub enum InputError {
    #[error("XDG portal error: {0}")]
    Portal(#[from] ashpd::Error),
    #[error("token store error: {0}")]
    Vision(#[from] agent_vision::VisionError),
    #[error("no ScreenCast stream available for pointer coordinates")]
    MissingStream,
    #[error("unsupported key or character: {0}")]
    UnsupportedKey(String),
}
