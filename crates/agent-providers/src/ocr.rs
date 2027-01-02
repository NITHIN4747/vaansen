use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;

use crate::traits::{CroppedOcrRequest, OcrLine, OcrProvider, ProviderError};

#[derive(Clone, Debug)]
pub struct LoopbackOcrClient {
    endpoint_url: String,
    http: reqwest::Client,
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
        let resp: OcrHttpResp = self
            .http
            .post(url)
            .header("content-type", "application/octet-stream")
            .header("x-crop-x", crop.region.x.to_string())
            .header("x-crop-y", crop.region.y.to_string())
            .header("x-crop-width", crop.width.to_string())
            .header("x-crop-height", crop.height.to_string())
            .body(crop.rgba_crop)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(resp.lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_vision::DirtyRegion;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn sends_dirty_crop_and_parses_ocr_lines() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");

        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = [0_u8; 4096];
            let n = sock.read(&mut buf).await.expect("read");
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(req.contains("POST /ocr "));
            assert!(req.to_ascii_lowercase().contains("x-crop-width: 64"));
            let body = r#"{"lines":[{"text":"Sign in","x":80,"y":90,"width":40,"height":16}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.expect("write");
        });

        let client = LoopbackOcrClient::new(format!("http://{addr}"), Duration::from_secs(5))
            .expect("client");
        let lines = client
            .recognize_crop(CroppedOcrRequest {
                region: DirtyRegion {
                    x: 64,
                    y: 64,
                    width: 64,
                    height: 64,
                },
                width: 64,
                height: 64,
                rgba_crop: vec![0_u8; 64 * 64 * 4],
            })
            .await
            .expect("ocr");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "Sign in");
    }
}
