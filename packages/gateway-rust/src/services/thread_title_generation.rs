use super::normalize_generated_thread_title;
use crate::{
    contracts::bounded_json::Utf16Text,
    execution::process_runner::ProcessCancellation,
    services::{
        jait_llm::{
            JaitLlmConfig, ResolveJaitLlmOptions, ResolvedJaitLlmConfig, call_jait_llm_completion,
            completion_client, completion_url, infer_context_window, resolve_jait_llm_config,
        },
        jait_models::JaitBackend,
    },
    text::js_trim,
    tools::core_io::HostError,
};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::sync::mpsc;

pub const THREAD_TITLE_PROMPT: &str =
    "Reply with ONLY a short task title (3-8 words). No quotes, bullets, or commentary.";
pub const TITLE_TURN_TIMEOUT: Duration = Duration::from_secs(30);

/// Dropping this subscription unregisters the provider listener, including on
/// timeout, send failure or caller cancellation. The provider owns session scope.
pub struct TitleSubscription {
    pub events: mpsc::UnboundedReceiver<Value>,
    pub unsubscribe: Option<Box<dyn FnOnce() + Send>>,
}
impl Drop for TitleSubscription {
    fn drop(&mut self) {
        if let Some(unsubscribe) = self.unsubscribe.take() {
            unsubscribe();
        }
    }
}
pub trait TitleProvider: Send + Sync {
    fn subscribe(&self) -> Result<TitleSubscription, HostError>;
    fn send_turn(&self, session: &str, prompt: &str) -> BoxFuture<'static, Result<(), HostError>>;
}

/// Accumulates provider text and settles on the first terminal event.
#[derive(Default)]
pub(crate) struct TitleTurnText {
    text: String,
    remote_aliases: bool,
}

impl TitleTurnText {
    pub(crate) fn with_remote_aliases() -> Self {
        Self {
            remote_aliases: true,
            ..Self::default()
        }
    }

    pub(crate) fn collect(&mut self, event: &Value) -> Option<Result<String, String>> {
        match event["type"].as_str() {
            Some("token") => self.text.push_str(event["content"].as_str().unwrap_or("")),
            Some("message") if event["role"] == "assistant" => {
                // The full assistant message replaces the streamed tokens.
                self.text = event["content"].as_str().unwrap_or("").into();
            }
            Some("text.delta" | "content.delta" | "message.delta" | "turn.delta" | "text")
                if self.remote_aliases =>
            {
                let delta = event
                    .get("delta")
                    .or_else(|| event.get("text"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                self.text.push_str(delta);
            }
            Some("turn.completed" | "session.completed") => {
                if self.remote_aliases && self.text.is_empty() {
                    self.text = event
                        .get("content")
                        .or_else(|| event.get("text"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .into();
                }
                return Some(Ok(std::mem::take(&mut self.text)));
            }
            // Fail fast so the caller can fall back if an unattended title
            // turn starts a tool or asks for approval.
            Some("tool.start" | "tool.approval-required") => {
                return Some(Err("Unexpected tool use in provider turn".into()));
            }
            Some("session.error") => {
                return Some(Err(event["error"].as_str().unwrap_or("").into()));
            }
            _ => {}
        }
        None
    }
}

pub async fn generate_title_via_turn(
    provider: &dyn TitleProvider,
    session: &str,
    task: &str,
) -> Result<String, HostError> {
    let mut subscription = provider.subscribe()?;
    let mut send = provider.send_turn(
        session,
        &format!("{THREAD_TITLE_PROMPT}\n\n{}", js_trim(task)),
    );
    let deadline = tokio::time::sleep(TITLE_TURN_TIMEOUT);
    tokio::pin!(deadline);
    let mut sent = false;
    let mut send_error = None;
    let mut closed = false;
    let mut text = TitleTurnText::default();
    loop {
        tokio::select! {
            biased;
            _ = &mut deadline => return Err(HostError::Error("Provider turn timed out".into())),
            event = subscription.events.recv(), if !closed => {
                let Some(event) = event else { closed=true; continue; };
                if event["sessionId"].as_str()!=Some(session) { continue; }
                if let Some(result) = text.collect(&event) {
                    return result.map(|text| js_trim(&text).into()).map_err(HostError::Error);
                }
            }
            result = &mut send, if !sent => {
                // Provider callbacks may enqueue completion before send_turn
                // rejects. JavaScript settles on that earlier callback; consume
                // already queued events before surfacing the send failure.
                send_error = result.err();
                sent = true;
            }
            _ = std::future::ready(()), if send_error.is_some() => {
                return Err(send_error.take().expect("guarded send error"));
            }
        }
    }
}

#[derive(Clone, Debug)]
pub enum TitleApiOperation {
    /// The existing shared resolver owns backend aliases, model selection and
    /// endpoint configuration. Forward the original config and optional values.
    ResolveLlm(Value),
    CompleteLlm {
        config: Value,
        messages: Value,
        options: Value,
    },
    /// HTTP port returns {status, body}; body is the parsed response JSON.
    /// It owns URL policy, connect/overall deadlines, output limits and cancellation.
    Fetch {
        url: String,
        headers: Value,
        body: Value,
    },
}
pub type TitleApiPort =
    Arc<dyn Fn(TitleApiOperation) -> BoxFuture<'static, Result<Value, HostError>> + Send + Sync>;

#[derive(Debug, Clone, PartialEq)]
pub enum TitleError {
    Host(HostError),
    TypeError(String),
}
impl From<HostError> for TitleError {
    fn from(error: HostError) -> Self {
        Self::Host(error)
    }
}
impl TitleError {
    /// The text reported to the warning log and the caller's fallback path.
    pub fn message(self) -> String {
        match self {
            Self::Host(HostError::Error(message)) | Self::TypeError(message) => message,
            Self::Host(HostError::Thrown(value)) => value.to_string(),
        }
    }
}

fn string<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}
fn nonempty_key<'a>(keys: &'a Value, key: &str) -> Option<&'a str> {
    keys[key].as_str().map(js_trim).filter(|s| !s.is_empty())
}
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::String(v) => !v.is_empty(),
        Value::Number(v) => v.as_f64().is_some_and(|n| n != 0.0),
        _ => true,
    }
}
pub async fn generate_title_via_api(
    options: &Value,
    port: &TitleApiPort,
) -> Result<Utf16Text, TitleError> {
    let raw = call_llm(options, port).await?;
    let title = normalize_generated_thread_title(&raw, "");
    if title.0.is_empty() {
        return Err(HostError::Error("Title generation returned no usable title".into()).into());
    }
    Ok(title)
}
async fn call_llm(options: &Value, port: &TitleApiPort) -> Result<String, TitleError> {
    let empty = json!({});
    let keys = options
        .get("apiKeys")
        .filter(|v| !v.is_null())
        .unwrap_or(&empty);
    let config = &options["config"];
    let messages = json!([
        {"role":"system","content":THREAD_TITLE_PROMPT},
        {"role":"user","content":js_trim(string(options,"task"))}
    ]);
    if truthy(&options["jaitBackend"]) {
        let mut input =
            json!({"config":config,"apiKeys":keys,"jaitBackend":options["jaitBackend"]});
        if let Some(model) = options.get("model") {
            input["requestedModel"] = model.clone();
        }
        let llm = port(TitleApiOperation::ResolveLlm(input)).await?;
        if !truthy(&llm["openaiApiKey"]) {
            return Err(HostError::Error(format!(
                "{} API key is not configured",
                string(&llm, "backend").to_uppercase()
            ))
            .into());
        }
        return port(TitleApiOperation::CompleteLlm {
            config: llm,
            messages,
            options: json!({"maxTokens":512,"temperature":0.2}),
        })
        .await?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| {
            TitleError::from(HostError::Error(
                "Title generation returned no usable title".into(),
            ))
        });
    }
    let openai =
        nonempty_key(keys, "OPENAI_API_KEY").is_some() || config["llmProvider"] == "openai";
    let (url, headers, body) = if openai {
        let key =
            nonempty_key(keys, "OPENAI_API_KEY").unwrap_or_else(|| string(config, "openaiApiKey"));
        if key.is_empty() {
            return Err(HostError::Error("OPENAI_API_KEY is not configured".into()).into());
        }
        let base = nonempty_key(keys, "OPENAI_BASE_URL")
            .unwrap_or_else(|| string(config, "openaiBaseUrl"));
        let model = nonempty_key(keys, "OPENAI_MODEL")
            .or_else(|| options["model"].as_str().filter(|s| !s.is_empty()))
            .unwrap_or_else(|| string(config, "openaiModel"));
        (
            format!("{}/chat/completions", base.trim_end_matches('/')),
            json!({"Content-Type":"application/json","Authorization":format!("Bearer {key}")}),
            json!({"model":model,"temperature":0.2,"max_tokens":512,"messages":messages}),
        )
    } else {
        (
            format!(
                "{}/api/chat",
                string(config, "ollamaUrl").trim_end_matches('/')
            ),
            json!({"Content-Type":"application/json"}),
            json!({"model":config["ollamaModel"],"stream":false,"messages":messages}),
        )
    };
    let response = port(TitleApiOperation::Fetch { url, headers, body }).await?;
    let status = response["status"].as_u64().unwrap_or(0);
    let backend = if openai { "OpenAI" } else { "Ollama" };
    if !(200..300).contains(&status) {
        return Err(
            HostError::Error(format!("{backend} title generation failed: {status}")).into(),
        );
    }
    let data = &response["body"];
    if data.is_null() {
        let field = if openai { "choices" } else { "message" };
        return Err(TitleError::TypeError(format!(
            "Cannot read properties of null (reading '{field}')"
        )));
    }
    if openai {
        let choices = &data["choices"];
        let first = if choices.is_object() {
            &choices["0"]
        } else {
            &choices[0]
        };
        let content = &first["message"]["content"];
        if let Some(content) = content.as_str() {
            return Ok(content.into());
        }
        if let Some(parts) = content.as_array() {
            let text = parts
                .iter()
                .filter(|p| p["type"] == "text")
                .map(|p| {
                    if p["text"].is_null() {
                        String::new()
                    } else {
                        crate::services::calendar::js_text(&p["text"])
                    }
                })
                .collect::<String>();
            return Ok(js_trim(&text).into());
        }
    } else if !data["message"]["content"].is_null() && !data["message"]["content"].is_string() {
        return Err(TitleError::TypeError(
            "Title response content.trim is not a function".into(),
        ));
    } else if let Some(content) = data["message"]["content"]
        .as_str()
        .map(js_trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(content.into());
    }
    Err(HostError::Error(format!("{backend} title generation returned no content")).into())
}

/// The title port for the composed gateway. Jait-backend resolution and the bounded
/// one-shot completion are the functions chat uses. The resolved key crosses only the
/// two in-process operations and is never returned to a client. The direct OpenAI and
/// Ollama branch uses the same validated endpoint and bounded HTTP client when a
/// caller supplies no Jait backend.
pub fn native_title_port() -> TitleApiPort {
    Arc::new(
        |operation: TitleApiOperation| -> BoxFuture<'static, Result<Value, HostError>> {
            Box::pin(native_title_operation(operation))
        },
    )
}

async fn native_title_operation(operation: TitleApiOperation) -> Result<Value, HostError> {
    match operation {
        TitleApiOperation::ResolveLlm(input) => {
            let api_keys: HashMap<String, String> = input["apiKeys"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
                .collect();
            let resolved = resolve_jait_llm_config(ResolveJaitLlmOptions {
                config: &JaitLlmConfig::from_environment(),
                api_keys: &api_keys,
                requested_model: input["requestedModel"].as_str(),
                jait_backend: input["jaitBackend"].as_str().and_then(JaitBackend::parse),
                strict_model: false,
            })
            .map_err(HostError::Error)?;
            Ok(json!({
                "backend": resolved.backend,
                "openaiApiKey": resolved.openai_api_key,
                "openaiBaseUrl": resolved.openai_base_url,
                "openaiModel": resolved.openai_model,
            }))
        }
        TitleApiOperation::CompleteLlm {
            config,
            messages,
            options,
        } => {
            let backend = serde_json::from_value::<JaitBackend>(config["backend"].clone())
                .map_err(|_| HostError::Error("Title backend is invalid".into()))?;
            let model = string(&config, "openaiModel").to_owned();
            let llm = ResolvedJaitLlmConfig {
                backend,
                openai_api_key: string(&config, "openaiApiKey").to_owned(),
                openai_base_url: string(&config, "openaiBaseUrl").to_owned(),
                context_window: infer_context_window(&model),
                openai_model: model,
                num_ctx: None,
            };
            let text = call_jait_llm_completion(
                &llm,
                messages.as_array().cloned().unwrap_or_default(),
                options["maxTokens"]
                    .as_u64()
                    .and_then(|tokens| u32::try_from(tokens).ok()),
                options["temperature"].as_f64(),
                "",
                &ProcessCancellation::default(),
            )
            .await
            .map_err(HostError::Error)?;
            Ok(Value::String(text))
        }
        TitleApiOperation::Fetch { url, headers, body } => {
            fetch_title_api(&url, &headers, &body).await
        }
    }
}

async fn fetch_title_api(
    url: &str,
    headers: &Value,
    body: &Value,
) -> Result<Value, HostError> {
    let url = completion_url(url).map_err(HostError::Error)?;
    let client = completion_client().map_err(HostError::Error)?;
    let mut request = client.post(url).json(body);
    if let Some(headers) = headers.as_object() {
        for (name, value) in headers {
            let name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| HostError::Error("Invalid title endpoint header".into()))?;
            let value = value
                .as_str()
                .ok_or_else(|| HostError::Error("Invalid title endpoint header".into()))?;
            let value = reqwest::header::HeaderValue::from_str(value)
                .map_err(|_| HostError::Error("Invalid title endpoint header".into()))?;
            request = request.header(name, value);
        }
    }
    let mut response = request
        .send()
        .await
        .map_err(|_| HostError::Error("Title endpoint request failed".into()))?;
    let status = response.status();
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| HostError::Error("Title endpoint response failed".into()))?
    {
        if bytes.len() + chunk.len() > 2 * 1024 * 1024 {
            return Err(HostError::Error(
                "Title endpoint response exceeded byte limit".into(),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    let parsed = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(_) if status.is_success() => {
            return Err(HostError::Error(
                "Invalid title endpoint response".into(),
            ));
        }
        // The caller checks status before reading the JSON body, matching the
        // TypeScript fetch path where response.json() is only called on success.
        Err(_) => Value::Null,
    };
    Ok(json!({"status": status.as_u16(), "body": parsed}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn read_http_request(
        socket: &mut tokio::net::TcpStream,
    ) -> (String, Value) {
        let mut request = Vec::new();
        let mut bytes = [0; 2048];
        let header_end = loop {
            let count = socket.read(&mut bytes).await.unwrap();
            assert!(count > 0 && request.len() < 32 * 1024);
            request.extend_from_slice(&bytes[..count]);
            if let Some(index) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                break index + 4;
            }
        };
        let headers = String::from_utf8(request[..header_end].to_vec()).unwrap();
        let lower = headers.to_ascii_lowercase();
        let length = lower
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .map(|value| value.trim().parse::<usize>().unwrap())
            .unwrap_or(0);
        while request.len() < header_end + length {
            let count = socket.read(&mut bytes).await.unwrap();
            assert!(count > 0);
            request.extend_from_slice(&bytes[..count]);
        }
        let body = serde_json::from_slice(&request[header_end..header_end + length]).unwrap();
        (headers, body)
    }

    async fn serve_once(
        response: String,
    ) -> (
        String,
        tokio::task::JoinHandle<(String, Value)>,
    ) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let (headers, body) = read_http_request(&mut socket).await;
            socket.write_all(response.as_bytes()).await.unwrap();
            (headers, body)
        });
        (format!("http://{address}/v1"), server)
    }

    fn title_options(base_url: &str) -> Value {
        json!({
            "task": "fix the build cache",
            "jaitBackend": "",
            "apiKeys": {},
            "config": {
                "llmProvider": "openai",
                "openaiApiKey": "test-key",
                "openaiBaseUrl": base_url,
                "openaiModel": "gpt-title-test",
                "ollamaUrl": "",
                "ollamaModel": ""
            }
        })
    }

    #[tokio::test]
    async fn direct_openai_title_fetch_posts_configured_request_and_parses_response() {
        let completion =
            json!({"choices": [{"message": {"content": "Fix build cache"}}]}).to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            completion.len(),
            completion
        );
        let (base_url, server) = serve_once(response).await;
        let options = title_options(&base_url);
        let title = tokio::time::timeout(
            Duration::from_secs(5),
            generate_title_via_api(&options, &native_title_port()),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(String::from_utf16(&title.0).unwrap(), "Fix build cache");
        let (headers, body) = tokio::time::timeout(Duration::from_secs(5), server)
            .await
            .unwrap()
            .unwrap();
        assert!(headers.starts_with("POST /v1/chat/completions HTTP/1.1"));
        let lower = headers.to_ascii_lowercase();
        assert!(lower.contains("authorization: bearer test-key"));
        assert!(lower.contains("content-type: application/json"));
        assert_eq!(body["model"], "gpt-title-test");
        assert_eq!(body["temperature"], 0.2);
        assert_eq!(body["max_tokens"], 512);
        assert_eq!(body["messages"][0]["content"], THREAD_TITLE_PROMPT);
        assert_eq!(body["messages"][1]["content"], "fix the build cache");
    }

    #[tokio::test]
    async fn direct_title_fetch_reports_non_success_status_without_reading_json() {
        let response = "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/unused\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string();
        let (base_url, server) = serve_once(response).await;
        let options = title_options(&base_url);
        let error = tokio::time::timeout(
            Duration::from_secs(5),
            generate_title_via_api(&options, &native_title_port()),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(error.message(), "OpenAI title generation failed: 302");
        tokio::time::timeout(Duration::from_secs(5), server)
            .await
            .unwrap()
            .unwrap();
    }
}
