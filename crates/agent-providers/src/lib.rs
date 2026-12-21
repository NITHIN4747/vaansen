pub mod llama_server;
pub mod ocr;
pub mod ollama;
pub mod stt;
pub mod traits;
pub mod tts;

pub use llama_server::{LlamaModelInfo, LlamaServerClient};
pub use ocr::LoopbackOcrClient;
pub use ollama::OllamaClient;
pub use stt::{SherpaSttEngine, SidecarWyomingStt};
pub use traits::{
    ChatMessage, CroppedOcrRequest, LlmProvider, LlmRequest, LlmStreamChunk, OcrLine, OcrProvider,
    ProviderError, SttProvider, TtsProvider,
};
pub use tts::{ClauseSplitter, FishAudioFree, SherpaTtsEngine};
