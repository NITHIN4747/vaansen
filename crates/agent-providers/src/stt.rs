use std::path::PathBuf;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::traits::{ProviderError, SttProvider};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SherpaSttEngine {
    MoonshineEn { model_dir: PathBuf },
    IndicConformerTaInt8 { model_dir: PathBuf },
    SenseVoice { model_dir: PathBuf },
}

#[derive(Clone, Debug)]
pub struct SidecarWyomingStt {
    endpoint_url: String,
    http: reqwest::Client,
}

#[derive(Serialize)]
struct SidecarSttReq<'a> {
    sample_rate_hz: u32,
    pcm_f32: &'a [f32],
}

#[derive(Deserialize)]
struct SidecarSttResp {
    text: String,
}

impl SidecarWyomingStt {
    pub fn new(endpoint_url: impl Into<String>, timeout: Duration) -> Result<Self, ProviderError> {
        let http = reqwest::Client::builder().timeout(timeout).build()?;
        Ok(Self {
            endpoint_url: endpoint_url.into().trim_end_matches('/').to_owned(),
            http,
        })
    }
}

#[async_trait]
impl SttProvider for SidecarWyomingStt {
    async fn transcribe_16k(&self, pcm_16k: &[f32]) -> Result<String, ProviderError> {
        let url = format!("{}/transcribe", self.endpoint_url);
        let resp: SidecarSttResp = self
            .http
            .post(url)
            .json(&SidecarSttReq {
                sample_rate_hz: 16_000,
                pcm_f32: pcm_16k,
            })
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(resp.text)
    }
}
