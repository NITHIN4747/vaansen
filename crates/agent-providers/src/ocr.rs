use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::traits::{CroppedOcrRequest, OcrLine, OcrProvider, ProviderError};

#[derive(Clone, Debug)]
pub struct LoopbackOcrClient {
    endpoint_url: String,
    http: reqwest::Client,
}

#[derive(Serialize)]
struct OcrHttpReq<'a> {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    rgba_len: usize,
    #[serde(skip)]
    _marker: std::marker::PhantomData<&'a [u8]>,
}

#[derive(Deserialize)]
struct OcrHttpResp {
    lines: Vec<OcrLine>,
}

impl LoopbackOcrClient {
    pub fn new(endpoint_url: impl Into<String>, timeout: Duration) -> Result<Self, ProviderError> {
        let http = reqwest::Client::builder().timeout(timeout).build()?;
        Ok(Self {
            endpoint_url: endpoint_url.into().trim_end_matches('/').to_owned(),
            http,
        })
    }
}

#[async_trait]
impl OcrProvider for LoopbackOcrClient {
    async fn recognize_crop(&self, crop: CroppedOcrRequest) -> Result<Vec<OcrLine>, ProviderError> {
        let url = format!("{}/ocr", self.endpoint_url);
        let req = OcrHttpReq {
            x: crop.region.x,
            y: crop.region.y,
            width: crop.width,
            height: crop.height,
            rgba_len: crop.rgba_crop.len(),
            _marker: std::marker::PhantomData,
        };
        let resp: OcrHttpResp = self
            .http
            .post(url)
            .json(&req)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(resp.lines)
    }
}
