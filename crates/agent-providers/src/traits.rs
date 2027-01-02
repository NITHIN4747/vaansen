use agent_vision::DirtyRegion;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::mpsc;

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("provider offline or disabled: {0}")]
    Offline(String),
    #[error("model unloaded: {0}")]
    Unloaded(String),
    #[error("provider request timed out")]
    Timeout,
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("parse error: {0}")]
    Parse(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_bmp_base64: Option<String>,
}

impl ChatMessage {
    #[must_use]
    pub fn text(role: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: content.into(),
            image_bmp_base64: None,
        }
    }

    #[must_use]
    pub fn with_image_bmp(
        role: impl Into<String>,
        content: impl Into<String>,
        image_bmp_base64: Option<String>,
    ) -> Self {
        Self {
            role: role.into(),
            content: content.into(),
            image_bmp_base64,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LlmRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub temperature: f32,
    pub max_tokens: u32,
    pub json_schema: Option<serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LlmStreamChunk {
    Delta(String),
    Done,
}

#[async_trait]
pub trait LlmProvider: Send + Sync {
    async fn chat_stream(
        &self,
        request: LlmRequest,
        tx: mpsc::Sender<LlmStreamChunk>,
    ) -> Result<(), ProviderError>;

    async fn unload(&self, model: &str) -> Result<(), ProviderError>;
}

#[async_trait]
pub trait SttProvider: Send + Sync {
    async fn transcribe_16k(&self, pcm_16k: &[f32]) -> Result<String, ProviderError>;
}

#[async_trait]
pub trait TtsProvider: Send + Sync {
    async fn synthesize_clause(&self, text: &str) -> Result<Vec<f32>, ProviderError>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CroppedOcrRequest {
    pub region: DirtyRegion,
    pub width: u32,
    pub height: u32,
    pub rgba_crop: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OcrLine {
    pub text: String,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[async_trait]
pub trait OcrProvider: Send + Sync {
    async fn recognize_crop(&self, crop: CroppedOcrRequest) -> Result<Vec<OcrLine>, ProviderError>;
}
