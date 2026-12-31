//! Bounded OpenAI chat/completions HTTP and incremental SSE transport.
//! Endpoints and credentials must come from authenticated server configuration,
//! never model arguments. Redirects are disabled so credentials cannot move hosts.
use super::provider_retry::{ProviderRetryClassification, classify, parse_retry_after_ms};
use crate::{
    execution::process_runner::ProcessCancellation, services::llm_headers::LlmRequestConfig,
    text::js_trim,
};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
    time::Duration,
};

pub type EventSink = Arc<dyn Fn(Value) -> BoxFuture<'static, Result<(), String>> + Send + Sync>;
pub type BatchEventSink =
    Arc<dyn Fn(Vec<Value>) -> BoxFuture<'static, Result<(), String>> + Send + Sync>;

#[derive(Clone)]
pub(crate) struct ScopedBatchSink {
    pub sink_ptr: usize,
    pub batch: BatchEventSink,
}

tokio::task_local! {
    pub(crate) static ACTIVE_BATCH_SINK: ScopedBatchSink;
}
pub const MAX_STREAM_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_FRAME_BYTES: usize = 256 * 1024;
pub const MAX_TOOL_ARGUMENT_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct OpenAiToolCall {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub function: OpenAiFunction,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct OpenAiFunction {
    pub name: String,
    pub arguments: String,
}
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedStream {
    pub content_text: String,
    pub thinking_text: String,
    pub tool_calls: Vec<OpenAiToolCall>,
    pub finish_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Value>,
    pub interrupted: bool,
}
/// Only measured per-prompt counts are retained. Context-window updates
/// describe capacity and must never be added to billed token totals.
#[derive(Default)]
pub(crate) struct ReportedTokens {
    input: u64,
    output: u64,
}

impl ReportedTokens {
    pub(crate) fn add_acp(&mut self, usage: &Value) {
        if let Some(counts) = super::usage::parse_acp_usage(usage, "prompt") {
            self.add_counts(&counts);
        }
    }

    pub(crate) fn add_counts(&mut self, counts: &super::usage::ModelUsage) {
        self.input = self.input.saturating_add(counts.input_tokens);
        self.output = self.output.saturating_add(counts.output_tokens);
    }

    pub(crate) fn add_stream(&mut self, usage: &Value) {
        self.add_acp(&json!({
            "inputTokens": usage["prompt_tokens"],
            "outputTokens": usage["completion_tokens"],
        }));
    }

    fn total(&self) -> Option<u64> {
        self.input
            .checked_add(self.output)
            .filter(|n| (1..=9_007_199_254_740_991).contains(n))
    }

    pub(crate) fn combine_followups(mut self, result: &mut Value) {
        if self.total().is_none() || !result.is_object() {
            return;
        }
        self.add_acp(&result["usage"]);
        if self.total().is_some() {
            result["usage"] = json!({"inputTokens":self.input,"outputTokens":self.output});
        }
    }

    pub(crate) fn stream_usage(&self) -> Option<Value> {
        let total = self.total()?;
        Some(
            json!({"prompt_tokens":self.input,"completion_tokens":self.output,"total_tokens":total}),
        )
    }

    pub(crate) fn summary(&self) -> Option<Value> {
        let total = self.total()?;
        Some(
            json!({"promptTokens":self.input,"completionTokens":self.output,
            "totalTokens":total,"tokenUsageEstimated":false,"costStatus":"unknown"}),
        )
    }
}

#[test]
fn usage_combines_followups_and_rounds_without_copying_provider_metadata() {
    let mut prompts = ReportedTokens::default();
    prompts.add_acp(&json!({"inputTokens":3,"outputTokens":2,"extra":"private"}));
    prompts.add_acp(&json!({"input_tokens":4,"output_tokens":1}));
    prompts.add_acp(&json!({"inputTokens":-1,"outputTokens":12}));
    let mut rounds = ReportedTokens::default();
    rounds.add_stream(&prompts.stream_usage().unwrap());
    rounds.add_stream(&json!({"prompt_tokens":5,"completion_tokens":6}));
    assert_eq!(
        rounds.summary().unwrap(),
        json!({"promptTokens":12,"completionTokens":9,"totalTokens":21,"tokenUsageEstimated":false,"costStatus":"unknown"})
    );
}

#[derive(Debug)]
pub enum StreamFailure {
    /// A size rejection before streaming, with no tool or token delivered.
    /// Carries the provider's status, redacted message and parsed window/input
    /// so callers can apply the same retry budget as an HTTP rejection instead
    /// of guessing from a bare boolean.
    ContextTooLarge {
        status: u16,
        message: String,
        window: Option<u64>,
        input: Option<u64>,
    },
    Http {
        status: u16,
        message: String,
    },
    RetryableHttp {
        status: u16,
        message: String,
        classification: ProviderRetryClassification,
    },
    RetryableStream(ProviderRetryClassification),
    RequestTooLarge,
    ContextRejected {
        status: u16,
        message: String,
        input_budget: f64,
        reported_window: bool,
    },
    Cancelled,
    Other(String),
    /// The provider refused a session setting the user chose. The text is fixed and written for the
    /// user, so no provider output reaches the client through it.
    SettingRejected(&'static str),
}
#[derive(Clone)]
pub struct OpenAiHttp {
    client: reqwest::Client,
    endpoint: String,
    headers: std::collections::BTreeMap<String, String>,
    secret: String,
}

fn model_http_client() -> Result<reqwest::Client, String> {
    // Share the connection pool and TLS setup. Endpoints and credentials are
    // supplied on individual requests, and redirects remain disabled.
    static CLIENT: Mutex<Option<reqwest::Client>> = Mutex::new(None);
    let error = "Model HTTP client could not be initialized";
    let mut client = CLIENT.lock().map_err(|_| error)?;
    if let Some(client) = client.as_ref() {
        return Ok(client.clone());
    }
    let built = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| error)?;
    *client = Some(built.clone());
    Ok(built)
}

impl OpenAiHttp {
    /// The caller explicitly authorizes this configured service endpoint. This
    /// is not a general URL-fetch path and must not accept request-body URLs.
    pub fn configured(base_url: &str, api_key: &str, session_id: &str) -> Result<Self, String> {
        Self::configured_for_backend(base_url, api_key, session_id, None)
    }

    pub fn configured_for_backend(
        base_url: &str,
        api_key: &str,
        session_id: &str,
        backend: Option<crate::services::jait_models::JaitBackend>,
    ) -> Result<Self, String> {
        let url = url::Url::parse(base_url).map_err(|_| "Invalid configured model endpoint")?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err("Invalid configured model endpoint".into());
        }
        let backend_str = backend.map(|b| {
            use crate::services::jait_models::JaitBackend;
            match b {
                JaitBackend::OpenAi => "openai",
                JaitBackend::OpenRouter => "openrouter",
                JaitBackend::Ollama => "ollama",
                JaitBackend::OmniRoute => "omniroute",
                JaitBackend::Gemini => "gemini",
                JaitBackend::Anthropic => "anthropic",
                JaitBackend::Grok => "grok",
                JaitBackend::Perplexity => "perplexity",
                JaitBackend::Moonshot => "moonshot",
                JaitBackend::Kimi => "kimi",
                JaitBackend::Vllm => "vllm",
                JaitBackend::OpenCodeGo => "opencode-go",
            }
            .to_owned()
        });
        let config = LlmRequestConfig::new(
            api_key.to_owned(),
            base_url.to_owned(),
            backend_str,
            Some(session_id.to_owned()),
        );
        Ok(Self {
            client: model_http_client()?,
            endpoint: format!("{}/chat/completions", base_url.trim_end_matches('/')),
            headers: config.headers(Some(session_id)),
            secret: api_key.into(),
        })
    }
    pub async fn stream(
        &self,
        body: Value,
        cancel: &ProcessCancellation,
        sink: EventSink,
    ) -> Result<ParsedStream, StreamFailure> {
        self.stream_observing_context(body, cancel, sink, |_| {})
            .await
    }

    fn post_json(&self, body: &Value) -> reqwest::RequestBuilder {
        self.headers
            .iter()
            .fold(
                self.client.post(&self.endpoint),
                |request, (name, value)| request.header(name, value),
            )
            .json(body)
    }

    pub(crate) async fn complete_checkpoint(
        &self,
        body: &Value,
        cancellation: &ProcessCancellation,
    ) -> Result<Value, StreamFailure> {
        let response = async {
            let mut response = self
                .post_json(body)
                .timeout(Duration::from_secs(60))
                .send()
                .await
                .map_err(|_| StreamFailure::Other("Model checkpoint request failed".into()))?;
            if !response.status().is_success() {
                return Err(StreamFailure::Http {
                    status: response.status().as_u16(),
                    message: "Model checkpoint request failed".into(),
                });
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| StreamFailure::Other("Model checkpoint response failed".into()))?
            {
                if bytes.len() + chunk.len() > MAX_FRAME_BYTES {
                    return Err(StreamFailure::Other(
                        "Model checkpoint response exceeds size limit".into(),
                    ));
                }
                bytes.extend_from_slice(&chunk);
            }
            serde_json::from_slice(&bytes)
                .map_err(|_| StreamFailure::Other("Invalid model checkpoint response".into()))
        };
        tokio::select! { biased;
            _ = cancellation.wait_cancelled() => Err(StreamFailure::Cancelled),
            result = response => result,
        }
    }

    pub(crate) async fn stream_observing_context(
        &self,
        body: Value,
        cancel: &ProcessCancellation,
        sink: EventSink,
        on_context_rejection: impl FnOnce(crate::services::model_context_limit::ContextRejection) + Send,
    ) -> Result<ParsedStream, StreamFailure> {
        if cancel.is_cancelled() {
            return Err(StreamFailure::Cancelled);
        }
        let request = self.post_json(&body).send();
        let mut response = tokio::select! {
            _=cancel.wait_cancelled()=>return Err(StreamFailure::Cancelled),
            result=request=>result.map_err(|_|StreamFailure::Other("Model connection failed".into()))?,
        };
        if cancel.is_cancelled() {
            return Err(StreamFailure::Cancelled);
        }
        if !response.status().is_success() {
            let status = response.status().as_u16();
            let retry_after_ms = parse_retry_after_ms(
                response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok()),
            );
            let mut bytes = Vec::new();
            loop {
                let next = tokio::select! {_=cancel.wait_cancelled()=>return Err(StreamFailure::Cancelled),result=response.chunk()=>result.map_err(|_|StreamFailure::Other("Model error response could not be read".into()))?};
                let Some(chunk) = next else {
                    break;
                };
                if bytes.len() + chunk.len() > MAX_FRAME_BYTES {
                    return Err(StreamFailure::Other(
                        "Model error response exceeds size limit".into(),
                    ));
                }
                bytes.extend_from_slice(&chunk);
            }
            let text = String::from_utf8_lossy(&bytes);
            let message = format_llm_error(status, &text);
            let context_rejection =
                crate::services::model_context_limit::context_rejection(status, &text);
            // Normalize JSON before redacting the copy used for user-visible retry detail.
            let retry_text = if self.secret.is_empty() {
                text
            } else {
                let normalized = serde_json::from_str::<Value>(&text)
                    .map(|value| value.to_string())
                    .unwrap_or_else(|_| text.into_owned());
                let quoted_secret = serde_json::to_string(&self.secret).expect("serializable key");
                normalized
                    .replace(&quoted_secret[1..quoted_secret.len() - 1], "[REDACTED]")
                    .replace(&self.secret, "[REDACTED]")
                    .into()
            };
            let message = if self.secret.is_empty() {
                message
            } else {
                message.replace(&self.secret, "[REDACTED]")
            };
            if let Some(rejection) = context_rejection {
                on_context_rejection(rejection);
                return Err(StreamFailure::ContextTooLarge {
                    status,
                    message,
                    window: rejection.window,
                    input: rejection.input,
                });
            }
            if let Some(mut classification) = classify(Some(status), Some(&retry_text)) {
                classification.retry_after_ms = retry_after_ms.or(classification.retry_after_ms);
                return Err(StreamFailure::RetryableHttp {
                    status,
                    message,
                    classification,
                });
            }
            return Err(StreamFailure::Http { status, message });
        }
        if !response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| {
                v.split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .eq_ignore_ascii_case("text/event-stream")
            })
        {
            return Err(StreamFailure::Other(
                "Model response is not an SSE stream".into(),
            ));
        }
        let batch_sink = ACTIVE_BATCH_SINK
            .try_with(|scoped| {
                (scoped.sink_ptr == Arc::as_ptr(&sink) as *const () as usize)
                    .then(|| scoped.batch.clone())
            })
            .ok()
            .flatten();
        let mut decoder = SseDecoder::default();
        loop {
            let next = tokio::select! {
                _=cancel.wait_cancelled()=>{decoder.parsed.interrupted=true;break;},
                result=response.chunk()=>result.map_err(|_|StreamFailure::Other("Model stream connection failed".into()))?,
            };
            let mut events = Vec::new();
            let mut eof = next.is_none();
            let mut decoded = decoder.read_events(next.as_deref(), &mut events);
            // Non-blockingly drain any additional HTTP chunks already buffered in hyper
            // so back-to-back tokens commit together without adding any delay.
            if batch_sink.is_some() {
                while !eof
                    && !decoder.done
                    && decoded.is_ok()
                    && events.len() < 32
                    && !cancel.is_cancelled()
                {
                    let ready = tokio::select! {
                        biased;
                        result = response.chunk() => Some(result),
                        _ = std::future::ready(()) => None,
                    };
                    match ready {
                        Some(Ok(Some(chunk))) => {
                            decoded = decoder.read_events(Some(&chunk), &mut events);
                        }
                        Some(Ok(None)) => {
                            eof = true;
                            decoded = decoder.read_events(None, &mut events);
                        }
                        Some(Err(_)) => {
                            return Err(StreamFailure::Other(
                                "Model stream connection failed".into(),
                            ));
                        }
                        None => break,
                    }
                }
            }
            if let Some(batch) = &batch_sink {
                if !events.is_empty() {
                    tokio::select! {
                        _=cancel.wait_cancelled()=>{decoder.parsed.interrupted=true;return Ok(decoder.result());},
                        result=tokio::time::timeout(Duration::from_secs(30), batch(events))=>result.map_err(|_|StreamFailure::Other("Model event consumer timed out".into()))?.map_err(StreamFailure::Other)?,
                    }
                }
            } else {
                for event in events {
                    tokio::select! {
                        _=cancel.wait_cancelled()=>{decoder.parsed.interrupted=true;return Ok(decoder.result());},
                        result=tokio::time::timeout(Duration::from_secs(30),sink(event))=>result.map_err(|_|StreamFailure::Other("Model event consumer timed out".into()))?.map_err(StreamFailure::Other)?,
                    }
                }
            }
            decoded.map_err(|error| error.into_stream_failure(&self.secret))?;
            if eof || decoder.done {
                break;
            }
        }
        if !decoder.parsed.interrupted && !decoder.done && decoder.parsed.finish_reason.is_none() {
            return Err(StreamFailure::Other(
                "Model stream ended before completion".into(),
            ));
        }
        Ok(decoder.result())
    }
}

/// Distinguishes an explicit provider error from malformed or oversized stream data.
#[derive(Debug)]
pub enum SseError {
    Protocol(String),
    Provider(Value),
}

impl From<&str> for SseError {
    fn from(message: &str) -> Self {
        Self::Protocol(message.into())
    }
}

impl SseError {
    pub(crate) fn into_stream_failure(self, secret: &str) -> StreamFailure {
        let error = match self {
            Self::Protocol(message) => return StreamFailure::Other(message),
            Self::Provider(error) => error,
        };
        let redact = |text: &str| {
            if secret.is_empty() {
                text.to_owned()
            } else {
                text.replace(secret, "[REDACTED]")
            }
        };
        let message = error
            .as_str()
            .or_else(|| error.get("message").and_then(Value::as_str));
        let mut fields = ["code", "type"]
            .into_iter()
            .filter_map(|field| error.get(field).and_then(Value::as_str))
            .collect::<Vec<_>>();
        fields.extend(message);
        let retry_text = redact(&fields.join(" "));
        if let Some(classification) = classify(None, Some(&retry_text)) {
            return StreamFailure::RetryableStream(classification);
        }
        let detail = redact(message.unwrap_or("Provider returned an error frame"));
        StreamFailure::Other(format!("Provider stream error: {detail}"))
    }
}

#[derive(Default)]
pub struct SseDecoder {
    buffer: Vec<u8>,
    bytes: usize,
    parsed: ParsedStream,
    calls: BTreeMap<i64, OpenAiToolCall>,
    slots: HashMap<String, i64>,
    provisional: HashMap<i64, String>,
    seq: usize,
    last_slot: i64,
    inline_buffer: String,
    inline_tag: Option<String>,
    event_data: String,
    done: bool,
}
impl SseDecoder {
    pub fn feed(&mut self, chunk: &[u8]) -> Result<Vec<Value>, SseError> {
        let mut events = Vec::new();
        self.read_events(Some(chunk), &mut events)?;
        Ok(events)
    }

    /// Keep completed events in wire order when the same network chunk also
    /// contains an error. The caller emits those events before handling the error.
    pub(crate) fn read_events(
        &mut self,
        chunk: Option<&[u8]>,
        events: &mut Vec<Value>,
    ) -> Result<(), SseError> {
        let Some(chunk) = chunk else {
            events.extend(self.finish()?);
            return Ok(());
        };
        if self.done {
            return Ok(());
        }
        self.bytes = self
            .bytes
            .checked_add(chunk.len())
            .ok_or("Model stream exceeds size limit")?;
        if self.bytes > MAX_STREAM_BYTES {
            return Err("Model stream exceeds size limit".into());
        }
        self.buffer.extend_from_slice(chunk);
        while let Some(index) = self.buffer.iter().position(|b| *b == b'\n') {
            if index > MAX_FRAME_BYTES {
                return Err("Model SSE frame exceeds size limit".into());
            }
            let line = self.buffer.drain(..=index).collect::<Vec<_>>();
            events.extend(
                self.line(
                    std::str::from_utf8(&line)
                        .map_err(|_| "Provider returned invalid UTF-8 SSE data")?,
                )?,
            );
            if self.done {
                self.buffer.clear();
                break;
            }
        }
        if self.buffer.len() > MAX_FRAME_BYTES {
            return Err("Model SSE frame exceeds size limit".into());
        }
        Ok(())
    }
    pub fn finish(&mut self) -> Result<Vec<Value>, SseError> {
        let remaining = std::mem::take(&mut self.buffer);
        let mut events = self.line(
            std::str::from_utf8(&remaining)
                .map_err(|_| "Provider returned invalid UTF-8 SSE data")?,
        )?;
        events.extend(self.dispatch()?);
        events.extend(self.inline_content("", true));
        Ok(events)
    }
    pub fn result(mut self) -> ParsedStream {
        self.parsed.tool_calls = self
            .calls
            .into_iter()
            .map(|(slot, mut call)| {
                if call.id.is_empty() {
                    call.id = self
                        .provisional
                        .remove(&slot)
                        .unwrap_or_else(|| format!("pending-{slot}"));
                }
                call
            })
            .collect();
        self.parsed
    }
    fn line(&mut self, line: &str) -> Result<Vec<Value>, SseError> {
        if self.done {
            return Ok(vec![]);
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            return self.dispatch();
        }
        if let Some(data) = line.strip_prefix("data:") {
            let data = data.strip_prefix(' ').unwrap_or(data);
            if self.event_data.len() + data.len() + 1 > MAX_FRAME_BYTES {
                return Err("Model SSE frame exceeds size limit".into());
            }
            if !self.event_data.is_empty() {
                self.event_data.push('\n');
            }
            self.event_data.push_str(data);
        }
        Ok(vec![])
    }
    fn dispatch(&mut self) -> Result<Vec<Value>, SseError> {
        if self.done || self.event_data.is_empty() {
            return Ok(vec![]);
        }
        let data = std::mem::take(&mut self.event_data);
        let payload = js_trim(&data);
        if payload == "[DONE]" {
            self.done = true;
            return Ok(self.inline_content("", true));
        }
        if payload.is_empty() {
            return Ok(vec![]);
        }
        let chunk: Value =
            serde_json::from_str(payload).map_err(|_| "Provider returned malformed SSE data")?;
        if let Some(error) = chunk
            .get("error")
            .filter(|v| !v.is_null() && **v != Value::Bool(false))
        {
            return Err(SseError::Provider(error.clone()));
        }
        if let Some(usage) = chunk
            .get("usage")
            .filter(|u| u["prompt_tokens"].is_number() && u["completion_tokens"].is_number())
        {
            let mut out = json!({"prompt_tokens":usage["prompt_tokens"],"completion_tokens":usage["completion_tokens"],"total_tokens":usage.get("total_tokens").cloned().unwrap_or_else(||json!(usage["prompt_tokens"].as_f64().unwrap()+usage["completion_tokens"].as_f64().unwrap()))});
            if let Some(cached) = usage["prompt_tokens_details"]
                .get("cached_tokens")
                .or_else(|| usage["input_tokens_details"].get("cached_tokens"))
                .filter(|v| v.is_number())
            {
                out["cached_tokens"] = cached.clone();
            }
            self.parsed.usage = Some(out);
        }
        let Some(choice) = chunk["choices"].as_array().and_then(|a| a.first()) else {
            return Ok(vec![]);
        };
        if let Some(finish) = choice
            .get("finish_reason")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            self.parsed.finish_reason = Some(finish.into());
        }
        let Some(delta) = choice.get("delta").filter(|v| !v.is_null()) else {
            return Ok(vec![]);
        };
        let mut events = vec![];
        if let Some(thinking) = delta
            .get("reasoning")
            .filter(|v| !v.is_null())
            .or_else(|| delta.get("reasoning_content"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            self.parsed.thinking_text.push_str(thinking);
            events.push(json!({"type":"thinking","content":thinking}));
        }
        if let Some(content) = delta
            .get("content")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            events.extend(self.inline_content(content, false));
        }
        if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for call in calls {
                let id = call
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty());
                // Snapshot and web consumers use JavaScript numbers for slots.
                // Reject malformed or non-exact indexes before emitting a durable delta.
                let index = match call.get("index") {
                    None => None,
                    Some(value) => Some(
                        value
                            .as_i64()
                            .filter(|index| (0..=9_007_199_254_740_991).contains(index))
                            .ok_or("Invalid provider tool-call index")?,
                    ),
                };
                if id.is_some_and(|id| id.len() > 512) {
                    return Err("Invalid provider tool-call identifier".into());
                }
                let slot = if let Some(existing) = id.and_then(|id| self.slots.get(id).copied()) {
                    if index.is_some_and(|index| index != existing) {
                        return Err("Provider changed a tool-call index".into());
                    }
                    existing
                } else if let Some(index) = index {
                    index
                } else if id.is_none() {
                    self.last_slot
                } else {
                    let mut free = 0;
                    while self.calls.contains_key(&free) {
                        free += 1;
                    }
                    free
                };
                if let Some(id) = id {
                    // The legacy client and snapshot use this prefix to identify
                    // placeholders; an ambiguous adoption would corrupt replay.
                    if self
                        .provisional
                        .iter()
                        .any(|(other, pending)| *other != slot && pending == id)
                        || self
                            .provisional
                            .get(&slot)
                            .is_some_and(|pending| pending != id && id.starts_with("pending-"))
                    {
                        return Err("Ambiguous provider tool-call identifier".into());
                    }
                    self.slots.insert(id.into(), slot);
                }
                self.last_slot = slot;
                if !self.calls.contains_key(&slot) && self.calls.len() >= 64 {
                    return Err("Model tool-call count exceeds limit".into());
                }
                let new = !self.calls.contains_key(&slot);
                let function = &call["function"];
                if new {
                    self.calls.insert(
                        slot,
                        OpenAiToolCall {
                            id: id.unwrap_or("").into(),
                            kind: "function".into(),
                            function: OpenAiFunction {
                                name: function["name"].as_str().unwrap_or("").into(),
                                arguments: String::new(),
                            },
                        },
                    );
                    if id.is_none() {
                        loop {
                            let candidate = format!("pending-{}", self.seq);
                            self.seq += 1;
                            if !self.slots.contains_key(&candidate) {
                                self.provisional.insert(slot, candidate);
                                break;
                            }
                        }
                    } else {
                        self.provisional.remove(&slot);
                    }
                }
                let existing = self.calls.get_mut(&slot).unwrap();
                if let Some(id) = id {
                    if !existing.id.is_empty() && existing.id != id {
                        return Err("Provider changed a tool-call identifier".into());
                    }
                    existing.id = id.into();
                    self.provisional.remove(&slot);
                }
                if !new {
                    existing
                        .function
                        .name
                        .push_str(function["name"].as_str().unwrap_or(""));
                }
                existing
                    .function
                    .arguments
                    .push_str(function["arguments"].as_str().unwrap_or(""));
                if existing.function.arguments.len() > MAX_TOOL_ARGUMENT_BYTES
                    || existing.function.name.len() > 512
                {
                    return Err("Model tool-call data exceeds limit".into());
                }
                let call_id = if existing.id.is_empty() {
                    self.provisional
                        .get(&slot)
                        .cloned()
                        .unwrap_or_else(|| format!("pending-{slot}"))
                } else {
                    existing.id.clone()
                };
                let mut event = json!({"type":"tool_call_delta","call_id":call_id,"index":slot,"provisional":existing.id.is_empty()});
                if let Some(name) = function["name"].as_str().filter(|s| !s.is_empty()) {
                    event["name_delta"] = json!(name);
                }
                // Names and arguments can arrive in fragments. Wait for the
                // sanitized tool start while this could still be browser.type.
                let name = existing.function.name.as_str();
                if !"browser_type".starts_with(name)
                    && !"browser.type".starts_with(name)
                    && let Some(args) = function["arguments"].as_str().filter(|s| !s.is_empty())
                {
                    event["args_delta"] = json!(args);
                }
                events.push(event);
            }
        }
        Ok(events)
    }
    fn inline_content(&mut self, content: &str, final_chunk: bool) -> Vec<Value> {
        self.inline_buffer.push_str(content);
        let mut events = vec![];
        loop {
            let lower = self.inline_buffer.to_ascii_lowercase();
            let tags: Vec<String> = if let Some(tag) = &self.inline_tag {
                vec![format!("</{tag}>")]
            } else {
                ["think", "thinking", "reasoning"]
                    .iter()
                    .map(|tag| format!("<{tag}>"))
                    .collect()
            };
            let found = tags
                .iter()
                .filter_map(|tag| lower.find(tag).map(|pos| (pos, tag)))
                .min_by_key(|(pos, _)| *pos);
            let (take, tag) = if let Some((pos, tag)) = found {
                (pos, Some(tag.clone()))
            } else {
                let hold = if final_chunk {
                    0
                } else {
                    tags.iter()
                        .flat_map(|tag| (1..tag.len()).filter(|len| lower.ends_with(&tag[..*len])))
                        .max()
                        .unwrap_or(0)
                };
                (self.inline_buffer.len() - hold, None)
            };
            if take > 0 {
                let text = self.inline_buffer.drain(..take).collect::<String>();
                let kind = if self.inline_tag.is_some() {
                    self.parsed.thinking_text.push_str(&text);
                    "thinking"
                } else {
                    self.parsed.content_text.push_str(&text);
                    "token"
                };
                events.push(json!({"type":kind,"content":text}));
            }
            let Some(tag) = tag else {
                break;
            };
            self.inline_buffer.drain(..tag.len());
            if self.inline_tag.is_some() {
                self.inline_tag = None;
            } else {
                self.inline_tag = Some(tag[1..tag.len() - 1].into());
            }
        }
        events
    }
}

pub(crate) fn credential_failure_message(status: u16) -> Option<&'static str> {
    match status {
        401 => Some("Your API key is invalid or expired. Please check your settings."),
        403 => Some("Access denied by the model provider. Please check your API key permissions."),
        _ => None,
    }
}

pub(crate) const FREE_USAGE_LIMIT: &str = "The provider's free usage limit has been reached.";

pub fn format_llm_error(status: u16, text: &str) -> String {
    if let Some(message) = credential_failure_message(status) {
        return message.into();
    }
    let parsed: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let error = &parsed["error"];
    let message = error.as_str().or_else(|| error["message"].as_str());
    match status {
        429 if error["type"] == "FreeUsageLimitError" => FREE_USAGE_LIMIT.into(),
        429 if error["code"] == "insufficient_quota"
            || message.is_some_and(|m| m.contains("quota")) =>
        {
            "You've exceeded your API quota. Please check your plan and billing details.".into()
        }
        429 => format!(
            "Rate limited by the model provider. Please wait a moment and try again.{}",
            message.map(|m| format!("\n{m}")).unwrap_or_default()
        ),
        500 | 502 | 503 => {
            format!("The model provider is experiencing issues ({status}). Please try again later.")
        }
        _ => message
            .map(|message| format!("Request failed ({status}): {message}"))
            .unwrap_or_else(|| format!("Request failed with status {status}. Please try again.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    fn frame(delta: Value) -> Vec<u8> {
        format!("data: {}\r\n\r\n", json!({"choices":[{"delta":delta}]})).into_bytes()
    }
    #[test]
    fn explicit_stream_errors_preserve_provider_codes_and_redact_details() {
        let secret = "test\"credential";
        let wire = format!(
            "data: {}\n\n",
            json!({"error":{"code":"rate_limit_error","message":format!("{secret}: try again in 2s")}})
        );
        let failure = SseDecoder::default()
            .feed(wire.as_bytes())
            .unwrap_err()
            .into_stream_failure(secret);
        let StreamFailure::RetryableStream(classification) = failure else {
            panic!("expected a retryable provider error");
        };
        assert_eq!(classification.retry_after_ms, Some(2_000));
        assert!(classification.detail.contains("[REDACTED]"));
        assert!(!classification.detail.contains(secret));

        for wire in [
            b"data: {rate_limit_error}\n\n".as_slice(),
            b"data: {\"error\":{\"code\":\"insufficient_quota\",\"message\":\"rate limit\"}}\n\n",
        ] {
            let failure = SseDecoder::default()
                .feed(wire)
                .unwrap_err()
                .into_stream_failure(secret);
            assert!(matches!(failure, StreamFailure::Other(_)));
        }
    }

    #[test]
    fn inline_reasoning_survives_every_byte_split_and_multiple_blocks() {
        let wire = frame(
            json!({"content":"<think>secret 🦀</think>Hello <reasoning>more</reasoning>world<"}),
        );
        for width in 1..wire.len() {
            let mut decoder = SseDecoder::default();
            let mut events = vec![];
            for chunk in wire.chunks(width) {
                events.extend(decoder.feed(chunk).unwrap());
            }
            events.extend(decoder.finish().unwrap());
            let result = decoder.result();
            assert_eq!(result.content_text, "Hello world<");
            assert_eq!(result.thinking_text, "secret 🦀more");
            let tokens = events
                .iter()
                .filter(|e| e["type"] == "token")
                .map(|e| e["content"].as_str().unwrap())
                .collect::<String>();
            assert_eq!(tokens, result.content_text);
        }
    }
    #[test]
    fn incremental_reasoning_never_leaks_into_tokens() {
        let mut decoder = SseDecoder::default();
        let mut events = vec![];
        for text in ["<thi", "nk>sec", "ret", "</th", "ink>Visible"] {
            events.extend(decoder.feed(&frame(json!({"content":text}))).unwrap());
        }
        let result = decoder.result();
        assert_eq!(result.content_text, "Visible");
        assert_eq!(result.thinking_text, "secret");
        assert!(
            events
                .iter()
                .filter(|e| e["type"] == "token")
                .all(|e| e["content"] == "Visible")
        );
    }
    #[test]
    fn multiline_sse_and_null_delta_finish_and_usage_are_retained() {
        let mut decoder = SseDecoder::default();
        decoder
            .feed(
                br#": comment
data: {"choices": [],
data: "usage":{"prompt_tokens":4,"completion_tokens":2}}

"#,
            )
            .unwrap();
        decoder
            .feed(
                br#"data: {"choices":[{"delta":null,"finish_reason":"stop"}]}

"#,
            )
            .unwrap();
        let result = decoder.result();
        assert_eq!(result.finish_reason.as_deref(), Some("stop"));
        assert_eq!(result.usage.unwrap()["total_tokens"], 6.0);
    }
    #[test]
    fn done_stops_processing_trailing_malformed_data() {
        let mut decoder = SseDecoder::default();
        decoder.feed(b"data: [DONE]\n\ndata: broken\n\n").unwrap();
        assert!(decoder.done);
        assert!(decoder.feed(b"not SSE").unwrap().is_empty());
    }
    #[test]
    fn password_entry_never_streams_partial_browser_arguments() {
        let mut decoder = SseDecoder::default();
        for (name, args) in [
            ("browser_", r##"{"selector":"#login","password":"fixture-"##),
            ("type", r#"secret"}"#),
        ] {
            let events = decoder
                .feed(&frame(json!({"tool_calls":[{
                    "index":0,"id":"fill","function":{"name":name,"arguments":args}
                }]})))
                .unwrap();
            assert!(events.iter().all(|event| event.get("args_delta").is_none()));
        }
        let call = &decoder.result().tool_calls[0];
        assert_eq!(call.function.name, "browser_type");
        let args: Value = serde_json::from_str(&call.function.arguments).unwrap();
        assert_eq!(args["password"], "fixture-secret");
    }

    #[test]
    fn interleaved_sparse_tool_slots_do_not_overwrite_calls() {
        let mut decoder = SseDecoder::default();
        for delta in [
            json!({"tool_calls":[{"index":7,"id":"a","function":{"name":"first","arguments":"{"}}]}),
            json!({"tool_calls":[{"id":"b","function":{"name":"second","arguments":"{}"}}]}),
            json!({"tool_calls":[{"index":7,"function":{"arguments":"}"}}]}),
        ] {
            decoder.feed(&frame(delta)).unwrap();
        }
        let calls = decoder.result().tool_calls;
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].id, "b");
        assert_eq!(calls[1].function.arguments, "{}");
    }
    #[test]
    fn conflicting_ids_and_indices_are_rejected() {
        for next in [
            json!({"index":0,"id":"other"}),
            json!({"index":1,"id":"same"}),
            json!({"index":-1}),
        ] {
            let mut decoder = SseDecoder::default();
            decoder
                .feed(&frame(
                    json!({"tool_calls":[{"index":0,"id":"same","function":{"name":"x"}}]}),
                ))
                .unwrap();
            assert!(decoder.feed(&frame(json!({"tool_calls":[next]}))).is_err());
        }
    }
    #[test]
    fn provisional_provider_id_collisions_fail_closed() {
        let mut decoder = SseDecoder::default();
        decoder
            .feed(&frame(
                json!({"tool_calls":[{"index":4,"function":{"name":"x"}}]}),
            ))
            .unwrap();
        assert!(
            decoder
                .feed(&frame(json!({"tool_calls":[{"index":1,"id":"pending-0"}]})))
                .is_err()
        );
        let mut decoder = SseDecoder::default();
        decoder
            .feed(&frame(
                json!({"tool_calls":[{"index":4,"function":{"name":"x"}}]}),
            ))
            .unwrap();
        assert!(
            decoder
                .feed(&frame(json!({"tool_calls":[{"index":4,"id":"pending-3"}]})))
                .is_err()
        );
        let mut decoder = SseDecoder::default();
        decoder
            .feed(&frame(json!({"tool_calls":[{"index":1,"id":"pending-0"}]})))
            .unwrap();
        let events = decoder
            .feed(&frame(
                json!({"tool_calls":[{"index":4,"function":{"name":"x"}}]}),
            ))
            .unwrap();
        assert_eq!(events[0]["call_id"], "pending-1");
    }
    #[test]
    fn provider_marks_provisional_identity_even_when_real_id_matches() {
        let mut decoder = SseDecoder::default();
        let pending = decoder
            .feed(&frame(
                json!({"tool_calls":[{"index":4,"function":{"name":"x"}}]}),
            ))
            .unwrap();
        assert_eq!(pending[0]["call_id"], "pending-0");
        assert_eq!(pending[0]["provisional"], true);
        let adopted = decoder
            .feed(&frame(json!({"tool_calls":[{"index":4,"id":"pending-0"}]})))
            .unwrap();
        assert_eq!(adopted[0]["call_id"], "pending-0");
        assert_eq!(adopted[0]["provisional"], false);
        let later = decoder
            .feed(&frame(
                json!({"tool_calls":[{"index":4,"function":{"arguments":"{}"}}]}),
            ))
            .unwrap();
        assert_eq!(later[0]["provisional"], false);
    }
    #[test]
    fn adopted_provisional_id_can_be_reused_by_another_slot() {
        let mut decoder = SseDecoder::default();
        decoder
            .feed(&frame(
                json!({"tool_calls":[{"index":4,"function":{"name":"x"}}]}),
            ))
            .unwrap();
        let adopted = decoder
            .feed(&frame(json!({"tool_calls":[{"index":4,"id":"real-4"}]})))
            .unwrap();
        assert_eq!(adopted[0]["call_id"], "real-4");
        let reused = decoder
            .feed(&frame(
                json!({"tool_calls":[{"index":1,"id":"pending-0","function":{"name":"y"}}]}),
            ))
            .unwrap();
        assert_eq!(reused[0]["call_id"], "pending-0");
        assert_eq!(decoder.result().tool_calls.len(), 2);
    }
    #[test]
    fn provider_rejects_unrepresentable_and_malformed_tool_slots() {
        for index in [
            json!(-1),
            json!(9_007_199_254_740_992_i64),
            json!(1.5),
            json!("1"),
            json!(null),
        ] {
            let mut decoder = SseDecoder::default();
            assert!(
                decoder
                    .feed(&frame(
                        json!({"tool_calls":[{"index":index,"function":{"name":"x"}}]})
                    ))
                    .is_err()
            );
            assert!(decoder.result().tool_calls.is_empty());
        }
        let mut decoder = SseDecoder::default();
        let events = decoder
            .feed(&frame(
                json!({"tool_calls":[{"index":9_007_199_254_740_991_i64,"function":{"name":"x"}}]}),
            ))
            .unwrap();
        assert_eq!(events[0]["index"], json!(9_007_199_254_740_991_i64));
    }
    #[test]
    fn malformed_utf8_and_bounded_frames_are_rejected() {
        assert!(SseDecoder::default().feed(b"data: \xff\n").is_err());
        assert!(
            SseDecoder::default()
                .feed(&vec![b'x'; MAX_FRAME_BYTES + 1])
                .is_err()
        );
        let mut decoder = SseDecoder::default();
        assert!(decoder.feed(&frame(json!({"tool_calls":[{"function":{"arguments":"x".repeat(MAX_TOOL_ARGUMENT_BYTES+1)}}]}))).is_err());
        let mut decoder = SseDecoder::default();
        decoder.feed(b"data: bad JSON").unwrap();
        assert!(decoder.finish().is_err());
    }
    async fn server(response: String, hold: bool) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = vec![];
            let mut buffer = [0; 4096];
            while !request.windows(4).any(|v| v == b"\r\n\r\n") {
                let count = socket.read(&mut buffer).await.unwrap();
                if count == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..count]);
            }
            socket.write_all(response.as_bytes()).await.unwrap();
            if hold {
                std::future::pending::<()>().await;
            }
            String::from_utf8(request).unwrap()
        });
        (base, task)
    }
    fn sink() -> EventSink {
        Arc::new(|_| Box::pin(async { Ok(()) }))
    }
    #[tokio::test]
    async fn cancellation_closes_a_stalled_model_stream() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buffer = [0; 4096];
            let mut request = Vec::new();
            while !request.windows(4).any(|v| v == b"\r\n\r\n") {
                let n = socket.read(&mut buffer).await.unwrap();
                assert_ne!(n, 0);
                request.extend_from_slice(&buffer[..n]);
            }
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").await.unwrap();
            let _ = ready_tx.send(());
            loop {
                if socket.read(&mut buffer).await.unwrap() == 0 {
                    break;
                }
            }
        });
        let cancel = ProcessCancellation::default();
        let control = cancel.clone();
        let stream = tokio::spawn(async move {
            OpenAiHttp::configured(&format!("{base}/"), "fixture-secret", "s")
                .unwrap()
                .stream(json!({}), &cancel, sink())
                .await
        });
        tokio::time::timeout(Duration::from_secs(2), ready_rx)
            .await
            .unwrap()
            .unwrap();
        control.cancel();
        let result = tokio::time::timeout(Duration::from_secs(2), stream)
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            result,
            Err(StreamFailure::Cancelled)
                | Ok(ParsedStream {
                    interrupted: true,
                    ..
                })
        ));
        tokio::time::timeout(Duration::from_secs(2), server)
            .await
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn done_completes_without_waiting_for_socket_eof() {
        let (base,task)=server("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: [DONE]\n\n".into(),true).await;
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            OpenAiHttp::configured(&format!("{base}/"), "fixture-secret", "s")
                .unwrap()
                .stream(json!({}), &ProcessCancellation::default(), sink()),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(!result.interrupted);
        task.abort();
    }
    #[tokio::test]
    async fn truncated_or_wrong_content_type_cannot_complete_a_turn() {
        for (mime, body) in [
            ("application/json", "{}"),
            (
                "text/event-stream",
                "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n",
            ),
        ] {
            let (base, task) = server(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nConnection: close\r\n\r\n{body}"
                ),
                false,
            )
            .await;
            assert!(matches!(
                OpenAiHttp::configured(&base, "key", "s")
                    .unwrap()
                    .stream(json!({}), &ProcessCancellation::default(), sink())
                    .await,
                Err(StreamFailure::Other(_))
            ));
            task.await.unwrap();
        }
    }
    #[tokio::test]
    async fn stream_errors_redact_credentials_and_redirects_are_not_followed() {
        for response in [
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"error\":{\"message\":\"fixture-secret\"}}\n\n",
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/leak\r\nContent-Length: 0\r\n\r\n",
        ] {
            let (base, task) = server(response.into(), false).await;
            let error = OpenAiHttp::configured(&base, "fixture-secret", "s")
                .unwrap()
                .stream(json!({}), &ProcessCancellation::default(), sink())
                .await
                .unwrap_err();
            assert!(!format!("{error:?}").contains("fixture-secret"));
            assert!(matches!(
                error,
                StreamFailure::Other(_) | StreamFailure::Http { status: 302, .. }
            ));
            let request = task.await.unwrap();
            assert!(request.starts_with("POST /chat/completions "));
            assert!(
                request
                    .to_lowercase()
                    .contains("authorization: bearer fixture-secret")
            );
        }
    }
    #[tokio::test]
    async fn cancellation_interrupts_a_stalled_sink() {
        let (base, task) = server(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{}",
                String::from_utf8(frame(json!({"content":"hello"}))).unwrap()
            ),
            true,
        )
        .await;
        let cancel = ProcessCancellation::default();
        let control = cancel.clone();
        let sink: EventSink = Arc::new(move |_| {
            control.cancel();
            Box::pin(std::future::pending())
        });
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            OpenAiHttp::configured(&base, "key", "s")
                .unwrap()
                .stream(json!({}), &cancel, sink),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(result.interrupted);
        task.abort();
    }
}
