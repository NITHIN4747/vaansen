use std::time::Duration;

use async_trait::async_trait;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::traits::{LlmProvider, LlmRequest, LlmStreamChunk, ProviderError};

#[derive(Clone, Debug)]
pub struct LlamaServerClient {
    base_url: String,
    http: reqwest::Client,
}

#[derive(Serialize)]
#[serde(untagged)]
enum OpenAiContent<'a> {
    Text(&'a str),
    Parts(Vec<OpenAiContentPart>),
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum OpenAiContentPart {
    Text { text: String },
    ImageUrl { image_url: OpenAiImageUrl },
}

#[derive(Serialize)]
struct OpenAiImageUrl {
    url: String,
}

#[derive(Serialize)]
struct OpenAiChatMessage<'a> {
    role: &'a str,
    content: OpenAiContent<'a>,
}

#[derive(Serialize)]
struct OpenAiChatReq<'a> {
    model: &'a str,
    messages: Vec<OpenAiChatMessage<'a>>,
    temperature: f32,
    max_tokens: u32,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_format: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct SseChoiceDelta {
    #[serde(default)]
    content: Option<String>,
}

#[derive(Deserialize)]
struct SseChoice {
    delta: SseChoiceDelta,
}

#[derive(Deserialize)]
struct SseChunk {
    choices: Vec<SseChoice>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlamaModelInfo {
    pub id: String,
}

#[derive(Deserialize)]
struct ModelsListResp {
    data: Vec<LlamaModelInfo>,
}

#[derive(Serialize)]
struct ModelOpReq<'a> {
    model: &'a str,
}

impl LlamaServerClient {
    pub fn new(base_url: impl Into<String>, timeout: Duration) -> Result<Self, ProviderError> {
        let http = reqwest::Client::builder().timeout(timeout).build()?;
        Ok(Self {
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            http,
        })
    }

    pub async fn list_models(&self) -> Result<Vec<LlamaModelInfo>, ProviderError> {
        let url = format!("{}/models", self.base_url);
        let resp: ModelsListResp = self
            .http
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(resp.data)
    }

    pub async fn load_model(&self, model_id: &str) -> Result<(), ProviderError> {
        let url = format!("{}/models/load", self.base_url);
        self.http
            .post(url)
            .json(&ModelOpReq { model: model_id })
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }
}

#[async_trait]
impl LlmProvider for LlamaServerClient {
    async fn chat_stream(
        &self,
        request: LlmRequest,
        tx: mpsc::Sender<LlmStreamChunk>,
    ) -> Result<(), ProviderError> {
        let url = format!("{}/v1/chat/completions", self.base_url);
        let response_format = request.json_schema.map(|schema| {
            serde_json::json!({
                "type": "json_schema",
                "json_schema": { "name": "action_intent", "schema": schema }
            })
        });
        let messages = request
            .messages
            .iter()
            .map(|m| {
                let content = match &m.image_bmp_base64 {
                    Some(b64) => OpenAiContent::Parts(vec![
                        OpenAiContentPart::Text {
                            text: m.content.clone(),
                        },
                        OpenAiContentPart::ImageUrl {
                            image_url: OpenAiImageUrl {
                                url: format!("data:image/bmp;base64,{b64}"),
                            },
                        },
                    ]),
                    None => OpenAiContent::Text(&m.content),
                };
                OpenAiChatMessage {
                    role: &m.role,
                    content,
                }
            })
            .collect();
        let body = OpenAiChatReq {
            model: &request.model,
            messages,
            temperature: request.temperature,
            max_tokens: request.max_tokens,
            stream: true,
            response_format,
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
            let text =
                std::str::from_utf8(&bytes).map_err(|e| ProviderError::Parse(e.to_string()))?;
            buf.push_str(text);

            while let Some(pos) = buf.find('\n') {
                let line = buf[..pos].trim().to_owned();
                buf.drain(..=pos);
                let Some(data) = line.strip_prefix("data:") else {
                    continue;
                };
                let data = data.trim();
                if data == "[DONE]" {
                    let _ = tx.send(LlmStreamChunk::Done).await;
                    return Ok(());
                }
                let parsed: SseChunk =
                    serde_json::from_str(data).map_err(|e| ProviderError::Parse(e.to_string()))?;
                for choice in parsed.choices {
                    if let Some(content) = choice.delta.content
                        && !content.is_empty()
                    {
                        let _ = tx.send(LlmStreamChunk::Delta(content)).await;
                    }
                }
            }
        }
        let _ = tx.send(LlmStreamChunk::Done).await;
        Ok(())
    }

    async fn unload(&self, model_id: &str) -> Result<(), ProviderError> {
        let url = format!("{}/models/unload", self.base_url);
        self.http
            .post(url)
            .json(&ModelOpReq { model: model_id })
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::traits::ChatMessage;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn streams_sse_chunks_and_handles_model_lifecycle() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");

        tokio::spawn(async move {
            for _ in 0..4 {
                let (mut sock, _) = listener.accept().await.expect("accept");
                let mut buf = [0_u8; 4096];
                let n = sock.read(&mut buf).await.expect("read");
                let req = String::from_utf8_lossy(&buf[..n]);

                let resp = if req.starts_with("GET /models ") {
                    let body = r#"{"data":[{"id":"qwen3.5:2b"}]}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                        body.len(),
                        body
                    )
                } else if req.starts_with("POST /models/load ")
                    || req.starts_with("POST /models/unload ")
                {
                    "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}".to_owned()
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"world!\"}}]}\n\ndata: [DONE]\n\n".to_owned()
                };
                sock.write_all(resp.as_bytes()).await.expect("write");
            }
        });

        let client = LlamaServerClient::new(format!("http://{addr}"), Duration::from_secs(5))
            .expect("client");
        let models = client.list_models().await.expect("list");
        assert_eq!(
            models,
            vec![LlamaModelInfo {
                id: "qwen3.5:2b".to_owned()
            }]
        );
        client.load_model("qwen3.5:2b").await.expect("load");

        let (tx, mut rx) = mpsc::channel(8);
        client
            .chat_stream(
                LlmRequest {
                    model: "qwen3.5:2b".to_owned(),
                    messages: vec![ChatMessage::text("user", "hi")],
                    temperature: 0.7,
                    max_tokens: 64,
                    json_schema: None,
                },
                tx,
            )
            .await
            .expect("stream");

        let mut out = String::new();
        while let Some(chunk) = rx.recv().await {
            match chunk {
                LlmStreamChunk::Delta(d) => out.push_str(&d),
                LlmStreamChunk::Done => break,
            }
        }
        assert_eq!(out, "Hello world!");
        client.unload("qwen3.5:2b").await.expect("unload");
    }
}
