use std::path::PathBuf;

use async_trait::async_trait;

use crate::traits::{ProviderError, TtsProvider};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SherpaTtsEngine {
    KokoroInt8MultiLang { model_dir: PathBuf },
    Supertonic3Int8 { model_dir: PathBuf },
    Piper { model_dir: PathBuf },
}

#[derive(Clone, Debug, Default)]
pub struct FishAudioFree {
    pub enabled: bool,
}

#[async_trait]
impl TtsProvider for FishAudioFree {
    async fn synthesize_clause(&self, _text: &str) -> Result<Vec<f32>, ProviderError> {
        Err(ProviderError::Offline(
            "FishAudioFree cloud TTS is disabled in default Pure-Local mode".to_owned(),
        ))
    }
}

#[derive(Debug, Default)]
pub struct ClauseSplitter {
    buf: String,
}

impl ClauseSplitter {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_delta(&mut self, delta: &str) -> Vec<String> {
        self.buf.push_str(delta);
        let mut clauses = Vec::new();
        while let Some(idx) = self.buf.find(['.', ',', '?', '!', ';', '\n']) {
            let clause = self.buf[..=idx].trim().to_owned();
            self.buf.drain(..=idx);
            if !clause.is_empty() {
                clauses.push(clause);
            }
        }
        clauses
    }

    pub fn flush(&mut self) -> Option<String> {
        let rest = self.buf.trim().to_owned();
        self.buf.clear();
        if rest.is_empty() { None } else { Some(rest) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_streaming_tokens_at_clause_boundaries() {
        let mut splitter = ClauseSplitter::new();
        assert!(splitter.push_delta("Opening terminal").is_empty());
        let c1 = splitter.push_delta(" now, checking ");
        assert_eq!(c1, vec!["Opening terminal now,"]);
        let c2 = splitter.push_delta("status!\nNext");
        assert_eq!(c2, vec!["checking status!"]);
        assert_eq!(splitter.flush().as_deref(), Some("Next"));
    }
}
