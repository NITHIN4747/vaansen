use std::time::Duration;

use async_trait::async_trait;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::traits::{ChatMessage, LlmProvider, LlmRequest, LlmStreamChunk, ProviderError};

#[derive(Clone, Debug)]
pub struct OllamaClient {
    base_url: String,
    http: reqwest::Client,
}

#[derive(Serialize)]
struct OllamaChatReq<'a> {
    model: &'a str,
    messages: &'a [ChatMessage],
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    keep_alive: Option<i32>,
}

#[derive(Deserialize)]
struct OllamaChatChunk {
    #[serde(default)]
    message: Option<OllamaMsg>,
    #[serde(default)]
    done: bool,
    #[serde(default)]
    done_reason: Option<String>,
}

#[derive(Deserialize)]
struct OllamaMsg {
    #[serde(default)]
    content: String,
}

impl OllamaClient {
    pub fn new(base_url: impl Into<String>, timeout: Duration) -> Result<Self, ProviderError> {
        let http = reqwest::Client::builder().timeout(timeout).build()?;
        Ok(Self {
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            http,
        })
    }
}

#[async_trait]
impl LlmProvider for OllamaClient {
    async fn chat_stream(
        &self,
        request: LlmRequest,
        tx: mpsc::Sender<LlmStreamChunk>,
    ) -> Result<(), ProviderError> {
        let url = format!("{}/api/chat", self.base_url);
        let body = OllamaChatReq {
            model: &request.model,
            messages: &request.messages,
            stream: true,
            keep_alive: None,
        };
        let resp = self
            .http
            .post(url)
            .json(&body)
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    ProviderError::Timeout
                } else {
                    ProviderError::Http(e)
                }
            })?
            .error_for_status()?;

        let mut stream = resp.bytes_stream();
        let mut buf = String::new();

        while let Some(item) = stream.next().await {
            let bytes = item?;
            let chunk_str =
                std::str::from_utf8(&bytes).map_err(|e| ProviderError::Parse(e.to_string()))?;
            buf.push_str(chunk_str);

            while let Some(pos) = buf.find('\n') {
                let line = buf[..pos].trim().to_owned();
                buf.drain(..=pos);
                if line.is_empty() {
                    continue;
                }
                let parsed: OllamaChatChunk =
                    serde_json::from_str(&line).map_err(|e| ProviderError::Parse(e.to_string()))?;
                if let Some(msg) = parsed.message
                    && !msg.content.is_empty()
                {
                    let _ = tx.send(LlmStreamChunk::Delta(msg.content)).await;
                }
                if parsed.done {
                    let _ = tx.send(LlmStreamChunk::Done).await;
                    return Ok(());
                }
            }
        }
        let _ = tx.send(LlmStreamChunk::Done).await;
        Ok(())
    }

    async fn unload(&self, model: &str) -> Result<(), ProviderError> {
        let url = format!("{}/api/chat", self.base_url);
        let body = OllamaChatReq {
            model,
            messages: &[],
            stream: false,
            keep_alive: Some(0),
        };
        let resp = self
            .http
            .post(url)
            .json(&body)
            .send()
            .await?
            .error_for_status()?;
        let parsed: OllamaChatChunk = resp.json().await?;
        if parsed.done_reason.as_deref() != Some("unload") {
            return Err(ProviderError::Parse(format!(
                "expected done_reason=unload, got {:?}",
                parsed.done_reason
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn unloads_model_with_keep_alive_zero() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");

        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = [0_u8; 4096];
            let n = sock.read(&mut buf).await.expect("read");
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(req.contains("\"keep_alive\":0"));
            assert!(req.contains("\"messages\":[]"));
            let body = r#"{"done":true,"done_reason":"unload"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.expect("write");
        });

        let client =
            OllamaClient::new(format!("http://{addr}"), Duration::from_secs(5)).expect("client");
        client.unload("qwen2.5-coder:7b").await.expect("unload");
    }
}
