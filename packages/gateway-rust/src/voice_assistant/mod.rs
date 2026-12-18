//! Per-connection Realtime relay state. One session owner calls these methods
//! sequentially; effects are applied in order by an authenticated WS host.
//! The event handling mirrors `packages/gateway/src/voice-assistant/service.ts`.
pub mod background;
pub mod builtins;
pub mod config;
pub mod delegation;
pub mod relay;
pub mod router;
pub mod tier_catalog;
pub mod tools;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum TranscriptRole {
    User,
    Assistant,
}

impl TranscriptRole {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

pub(crate) const VOICE_TRANSCRIPT_MESSAGE_PREFIX: &str = "voice-transcript-";

#[derive(Debug, PartialEq)]
pub struct TranscriptIdentity {
    pub id: String,
    pub created_at: String,
}

impl TranscriptIdentity {
    fn event(&self, role: TranscriptRole, text: &str, final_text: bool) -> Value {
        json!({
            "type": "transcript", "role": role.as_str(), "text": text, "final": final_text,
            "message": { "id": self.id, "createdAt": self.created_at },
        })
    }
}

#[derive(Debug, PartialEq)]
pub struct TranscriptMessage {
    pub role: TranscriptRole,
    pub content: String,
    pub identity: TranscriptIdentity,
    pub handoff_provider: Option<String>,
}
#[derive(Debug, PartialEq)]
pub enum Effect {
    Provider(Value),
    Client(Value),
    OpenChat,
    SaveTranscript {
        message: TranscriptMessage,
        publish: bool,
    },
    WorkspaceContext(Value),
    Tool {
        call_id: String,
        name: String,
        arguments: Value,
    },
    Close {
        code: u16,
        reason: &'static str,
    },
}
/// Assistant audio items the browser may truncate, newest last, at most eight.
const AUDIO_ITEMS: usize = 8;
struct AudioItem {
    id: String,
    content_index: i64,
    bytes: u64,
}
#[derive(Debug, PartialEq)]
enum PendingAnnouncement {
    Text(String),
    Instruction(Value),
}

#[derive(Default)]
pub struct RealtimeSession {
    ready: bool,
    response_in_progress: bool,
    user_speaking: bool,
    heard_user_speech: bool,
    pending_tool_response: bool,
    suppress_audio: bool,
    accepted_initial_text: bool,
    closed: bool,
    announcements: VecDeque<PendingAnnouncement>,
    audio_items: VecDeque<AudioItem>,
    calls: BTreeSet<String>,
    last_transcript_ms: i64,
    speech_timestamps: BTreeMap<String, i64>,
    transcript_drafts: BTreeMap<(TranscriptRole, String, i64), TranscriptIdentity>,
    finalized_transcripts: BTreeSet<(TranscriptRole, String, i64)>,
}
impl RealtimeSession {
    fn next_transcript_timestamp(&mut self) -> i64 {
        self.last_transcript_ms = chrono::Utc::now()
            .timestamp_millis()
            .max(self.last_transcript_ms + 1);
        self.last_transcript_ms
    }

    fn transcript_identity(&mut self, timestamp: Option<i64>) -> TranscriptIdentity {
        let millis = timestamp.unwrap_or_else(|| self.next_transcript_timestamp());
        TranscriptIdentity {
            id: format!(
                "{VOICE_TRANSCRIPT_MESSAGE_PREFIX}{}",
                crate::db::identifiers::uuidv7()
            ),
            created_at: crate::time::iso(millis).expect("valid transcript timestamp"),
        }
    }

    fn forward_transcript(
        &mut self,
        effects: &mut Vec<Effect>,
        role: TranscriptRole,
        event: &Value,
        text: &str,
        final_text: bool,
    ) {
        let id = event.get("item_id").and_then(Value::as_str).unwrap_or("");
        let index = event
            .get("content_index")
            .and_then(safe_integer)
            .unwrap_or_default();
        let key = (role, id.to_owned(), index);
        if self.finalized_transcripts.contains(&key) {
            return;
        }
        if text.is_empty() && (!final_text || !self.transcript_drafts.contains_key(&key)) {
            return;
        }
        let timestamp = self
            .speech_timestamps
            .get(id)
            .copied()
            .filter(|_| role == TranscriptRole::User);
        if final_text {
            let identity = self
                .transcript_drafts
                .remove(&key)
                .unwrap_or_else(|| self.transcript_identity(timestamp));
            if !id.is_empty() {
                self.finalized_transcripts.insert(key);
                if role == TranscriptRole::User {
                    self.speech_timestamps.remove(id);
                }
            }
            if text.trim().is_empty() {
                effects.push(Effect::Client(identity.event(role, "", true)));
            } else {
                effects.push(Effect::SaveTranscript {
                    message: TranscriptMessage {
                        role,
                        content: text.trim().to_owned(),
                        identity,
                        handoff_provider: None,
                    },
                    publish: true,
                });
            }
        } else {
            if !self.transcript_drafts.contains_key(&key) {
                let identity = self.transcript_identity(timestamp);
                self.transcript_drafts.insert(key.clone(), identity);
            }
            effects.push(Effect::Client(
                self.transcript_drafts[&key].event(role, text, false),
            ));
        }
    }

    /// The provider socket opened: configure the session. The browser hears
    /// `session.started` only once the provider confirms with `session.updated`.
    pub fn opened(&mut self, session_update: Value) -> Vec<Effect> {
        if self.closed || self.ready {
            return vec![];
        }
        vec![Effect::Provider(session_update)]
    }
    pub fn client(&mut self, event: &Value) -> Result<Vec<Effect>, String> {
        if !self.ready || self.closed {
            return Ok(vec![]);
        }
        let mut effects = vec![];
        match kind(event) {
            "chat.open" => effects.push(Effect::OpenChat),
            "workspace.context" => {
                if let Some(context) = event.get("context") {
                    effects.push(Effect::WorkspaceContext(context.clone()));
                }
            }
            "audio" => {
                let audio = event
                    .get("data")
                    .and_then(Value::as_str)
                    .ok_or("Invalid audio")?;
                if audio.len() > 512 * 1024 {
                    return Err("Audio frame too large".into());
                }
                effects.push(Effect::Provider(
                    json!({"type":"input_audio_buffer.append","audio":audio}),
                ));
            }
            "initial_text" => {
                let text = event
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if !self.accepted_initial_text
                    && !text.is_empty()
                    && text.encode_utf16().count() <= 4000
                {
                    self.accepted_initial_text = true;
                    effects.push(Effect::SaveTranscript {
                        message: TranscriptMessage {
                            role: TranscriptRole::User,
                            content: text.to_owned(),
                            identity: self.transcript_identity(None),
                            handoff_provider: None,
                        },
                        publish: false,
                    });
                    effects.push(Effect::Provider(json!({"type":"conversation.item.create","item":{"type":"message","role":"user","content":[{"type":"input_text","text":text}]}})));
                    self.request_response(&mut effects);
                    effects.push(status("thinking"));
                }
            }
            "wake_idle" => {
                if !self.accepted_initial_text
                    && !self.heard_user_speech
                    && !self.response_in_progress
                {
                    self.accepted_initial_text = true;
                    self.response_in_progress = true;
                    effects.push(Effect::Provider(json!({
                        "type": "response.create",
                        "response": {
                            "tool_choice": "none",
                            "instructions": "The wake word was followed by silence. Say only \"Yes?\" in the user's language, then listen."
                        }
                    })));
                    effects.push(status("thinking"));
                }
            }
            "commit" => effects.push(Effect::Provider(
                json!({"type":"input_audio_buffer.commit"}),
            )),
            "audio.truncate" => {
                let item_id = event.get("itemId").and_then(Value::as_str);
                let content_index = event.get("contentIndex").and_then(safe_integer);
                let end = event.get("audioEndMs").and_then(safe_integer);
                if let (Some(item_id), Some(content_index), Some(end)) =
                    (item_id, content_index, end)
                    && let Some(index) = self.audio_items.iter().position(|item| {
                        item.id == item_id
                            && item.content_index == content_index
                            && end >= 0
                            && end as u64 <= item.bytes / 48
                    })
                {
                    self.audio_items.remove(index);
                    effects.push(Effect::Provider(json!({"type":"conversation.item.truncate","item_id":item_id,"content_index":content_index,"audio_end_ms":end})));
                }
            }
            "interrupt" => {
                if self.response_in_progress {
                    self.suppress_audio = true;
                    effects.push(Effect::Provider(json!({"type":"response.cancel"})));
                }
                effects.push(Effect::Client(json!({"type":"audio.interrupt"})));
                effects.push(status("listening"));
            }
            "announce" => {
                let text = event
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if !text.is_empty() {
                    if text.len() > 8192 || self.announcements.len() >= 32 {
                        return Err("Announcement capacity reached".into());
                    }
                    self.announcements
                        .push_back(PendingAnnouncement::Text(text.into()));
                    if !self.response_in_progress {
                        self.flush(&mut effects);
                    }
                }
            }
            "stop" => {
                // The provider socket closes first; its close tells the browser the
                // session ended and closes the browser socket, as in the Node relay.
                effects.push(Effect::Provider(json!({"type":"input_audio_buffer.clear"})));
                effects.push(Effect::Client(
                    json!({"type":"error","message":"OpenAI session ended"}),
                ));
                effects.extend(self.close("OpenAI disconnected"));
            }
            _ => {}
        }
        Ok(effects)
    }
    pub fn provider(&mut self, event: &Value) -> Result<Vec<Effect>, String> {
        if self.closed {
            return Ok(vec![]);
        }
        if event.to_string().len() > 1024 * 1024 {
            return Err("Provider frame too large".into());
        }
        let mut effects = vec![];
        match kind(event) {
            "session.updated" => {
                if !self.ready {
                    self.ready = true;
                    effects.push(Effect::Client(json!({"type":"session.started"})));
                    effects.push(status("listening"));
                }
            }
            "response.created" => self.response_in_progress = true,
            "response.audio.delta" | "response.output_audio.delta" => {
                if let (false, Some(delta)) = (
                    self.suppress_audio,
                    event.get("delta").and_then(Value::as_str),
                ) {
                    let item_id = event.get("item_id").and_then(Value::as_str);
                    let content_index = event.get("content_index").and_then(safe_integer);
                    if let (Some(id), Some(content_index)) = (item_id, content_index) {
                        self.track_audio(id, content_index, delta);
                    }
                    let mut frame = Map::new();
                    frame.insert("type".into(), json!("audio"));
                    frame.insert("data".into(), json!(delta));
                    if let Some(id) = item_id {
                        frame.insert("itemId".into(), json!(id));
                    }
                    if let Some(index) = content_index {
                        frame.insert("contentIndex".into(), json!(index));
                    }
                    effects.push(Effect::Client(Value::Object(frame)));
                    effects.push(status("speaking"));
                }
            }
            "response.audio.done" | "response.output_audio.done" => {
                effects.push(Effect::Client(json!({"type":"audio.done"})));
            }
            "input_audio_buffer.committed" => {
                if let Some(id) = event.get("item_id").and_then(Value::as_str)
                    && !self.speech_timestamps.contains_key(id)
                {
                    let timestamp = self.next_transcript_timestamp();
                    self.speech_timestamps.insert(id.to_owned(), timestamp);
                }
            }
            "conversation.item.input_audio_transcription.failed" => {
                self.forward_transcript(&mut effects, TranscriptRole::User, event, "", true);
                if let Some(id) = event.get("item_id").and_then(Value::as_str) {
                    self.speech_timestamps.remove(id);
                }
            }
            "conversation.item.input_audio_transcription.delta" => {
                self.forward_transcript(
                    &mut effects,
                    TranscriptRole::User,
                    event,
                    transcript_delta(event),
                    false,
                );
            }
            "conversation.item.input_audio_transcription.completed" => {
                self.heard_user_speech = true;
                let text = crate::voice::normalize_transcript(transcript_text(event));
                self.forward_transcript(&mut effects, TranscriptRole::User, event, &text, true);
            }
            "response.audio_transcript.delta" | "response.output_audio_transcript.delta" => {
                if !self.suppress_audio {
                    self.forward_transcript(
                        &mut effects,
                        TranscriptRole::Assistant,
                        event,
                        transcript_delta(event),
                        false,
                    );
                }
            }
            "response.audio_transcript.done" | "response.output_audio_transcript.done" => {
                let text = if self.suppress_audio {
                    ""
                } else {
                    transcript_text(event)
                };
                self.forward_transcript(&mut effects, TranscriptRole::Assistant, event, text, true);
            }
            "response.function_call_arguments.done" => {
                let call_id = event
                    .get("call_id")
                    .and_then(Value::as_str)
                    .ok_or("Missing call id")?;
                let name = event
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or("Missing tool name")?;
                if call_id.len() > 512 || name.len() > 256 {
                    return Err("Tool identifier too long".into());
                }
                if self.calls.contains(call_id) {
                    return Ok(vec![]);
                }
                // An entire connection has a bounded deduplication window. Once
                // exhausted the host must end/reconnect; never repeat a side effect.
                if self.calls.len() >= 4096 {
                    return Err("Tool call capacity reached".into());
                }
                self.calls.insert(call_id.into());
                let arguments = event
                    .get("arguments")
                    .and_then(Value::as_str)
                    .and_then(|s| serde_json::from_str::<Value>(s).ok())
                    .filter(Value::is_object)
                    .unwrap_or_else(|| json!({}));
                effects.push(Effect::Client(
                    json!({"type":"tool_call","name":name,"status":"running"}),
                ));
                effects.push(status("thinking"));
                effects.push(Effect::Tool {
                    call_id: call_id.into(),
                    name: name.into(),
                    arguments,
                });
            }
            "error" => {
                let message = event
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("OpenAI error");
                if !message.contains("no active response") {
                    effects.push(Effect::Client(json!({"type":"error","message":message})));
                    if !self.ready {
                        self.closed = true;
                        self.announcements.clear();
                        effects.push(Effect::Close {
                            code: 4003,
                            reason: "OpenAI rejected session configuration",
                        });
                    }
                }
            }
            "input_audio_buffer.speech_started" => {
                // Provider VAD cancels generation itself; the browser drops queued playback.
                self.user_speaking = true;
                self.heard_user_speech = true;
                if self.response_in_progress {
                    self.suppress_audio = true;
                }
                effects.push(Effect::Client(json!({"type":"audio.interrupt"})));
                effects.push(status("listening"));
            }
            "input_audio_buffer.speech_stopped" => {
                // Automatic VAD is about to start the next response.
                self.user_speaking = false;
                self.response_in_progress = true;
            }
            "response.cancelled" | "response.done" => {
                self.response_in_progress = false;
                self.suppress_audio = false;
                if self.user_speaking {
                } else if self.pending_tool_response {
                    self.pending_tool_response = false;
                    self.request_response(&mut effects);
                } else if !self.announcements.is_empty() {
                    self.flush(&mut effects);
                } else {
                    effects.push(status("listening"));
                }
            }
            _ => {}
        }
        Ok(effects)
    }
    pub fn tool_completed(
        &mut self,
        call_id: &str,
        name: &str,
        result: &str,
    ) -> Result<Vec<Effect>, String> {
        if self.closed {
            return Ok(vec![]);
        }
        if !self.calls.contains(call_id) {
            return Err("Unknown voice tool call".into());
        }
        if result.len() > 256 * 1024 {
            return Err("Tool result too large".into());
        }
        if result == "__STOP_VOICE__" {
            let mut effects = vec![
                Effect::Client(
                    json!({"type":"tool_call","name":name,"status":"completed","result":"Ending session."}),
                ),
                status("disconnected"),
            ];
            effects.extend(self.close("Voice stopped by assistant"));
            return Ok(effects);
        }
        let mut effects = vec![
            Effect::Client(
                json!({"type":"tool_call","name":name,"status":"completed","result":result}),
            ),
            Effect::Provider(
                json!({"type":"conversation.item.create","item":{"type":"function_call_output","call_id":call_id,"output":result}}),
            ),
        ];
        if self.response_in_progress || self.user_speaking {
            self.pending_tool_response = true;
        } else {
            self.request_response(&mut effects);
        }
        Ok(effects)
    }
    pub fn enqueue_instruction(&mut self, response: Value) -> Result<Vec<Effect>, String> {
        if !self.ready || self.closed {
            return Ok(vec![]);
        }
        if self.announcements.len() >= 32 {
            return Err("Announcement capacity reached".into());
        }
        let mut effects = vec![];
        self.announcements
            .push_front(PendingAnnouncement::Instruction(response));
        if !self.response_in_progress {
            self.flush(&mut effects);
        }
        Ok(effects)
    }

    pub fn remove_announcement(&mut self, text: &str) {
        if let Some(position) = self.announcements.iter().position(
            |item| matches!(item, PendingAnnouncement::Text(existing) if existing == text),
        ) {
            self.announcements.remove(position);
        }
    }

    pub fn remove_instruction(&mut self, response: &Value) {
        if let Some(position) = self
            .announcements
            .iter()
            .position(|item| matches!(item, PendingAnnouncement::Instruction(existing) if existing == response))
        {
            self.announcements.remove(position);
        }
    }

    fn request_response(&mut self, effects: &mut Vec<Effect>) {
        self.response_in_progress = true;
        effects.push(Effect::Provider(json!({"type":"response.create"})));
    }
    fn flush(&mut self, effects: &mut Vec<Effect>) {
        if self.response_in_progress || self.user_speaking {
            return;
        }
        match self.announcements.pop_front() {
            Some(PendingAnnouncement::Text(text)) => {
                effects.push(Effect::Provider(json!({"type":"conversation.item.create","item":{"type":"message","role":"user","content":[{"type":"input_text","text":format!("System update. Speak this update to the user in one short sentence: {text}")}]}})));
                self.request_response(effects);
            }
            Some(PendingAnnouncement::Instruction(response)) => {
                self.response_in_progress = true;
                effects.push(Effect::Provider(
                    json!({"type":"response.create","response":response}),
                ));
            }
            None => {}
        }
    }
    fn track_audio(&mut self, id: &str, content_index: i64, delta: &str) {
        let bytes =
            crate::voice::decode_node_base64(delta).map_or(0, |decoded| decoded.len() as u64);
        if let Some(item) = self.audio_items.iter_mut().find(|item| item.id == id) {
            item.bytes += bytes;
            return;
        }
        if id.len() > 512 {
            return;
        }
        self.audio_items.push_back(AudioItem {
            id: id.into(),
            content_index,
            bytes,
        });
        if self.audio_items.len() > AUDIO_ITEMS {
            self.audio_items.pop_front();
        }
    }
    /// Host must cancel owned tool/background futures and close both sockets.
    pub fn close(&mut self, reason: &'static str) -> Vec<Effect> {
        if self.closed {
            return vec![];
        }
        self.closed = true;
        self.announcements.clear();
        vec![Effect::Close { code: 1000, reason }]
    }
}
fn kind(event: &Value) -> &str {
    event.get("type").and_then(Value::as_str).unwrap_or("")
}
/// `Number.isSafeInteger`: an integral JSON number within ±(2^53 − 1).
fn safe_integer(value: &Value) -> Option<i64> {
    const MAX: i64 = (1 << 53) - 1;
    let integer = value.as_i64().or_else(|| {
        value
            .as_f64()
            .filter(|n| n.fract() == 0.0 && n.abs() <= MAX as f64)
            .map(|n| n as i64)
    })?;
    (-MAX..=MAX).contains(&integer).then_some(integer)
}
fn status(status: &str) -> Effect {
    Effect::Client(json!({"type":"status","status":status}))
}
fn transcript_text(event: &Value) -> &str {
    event
        .get("transcript")
        .and_then(Value::as_str)
        .unwrap_or("")
}

fn transcript_delta(event: &Value) -> &str {
    event.get("delta").and_then(Value::as_str).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    fn ready() -> RealtimeSession {
        let mut session = RealtimeSession::default();
        assert_eq!(
            session.opened(json!({"type":"session.update"})),
            vec![Effect::Provider(json!({"type":"session.update"}))]
        );
        assert!(
            session
                .client(&json!({"type":"commit"}))
                .unwrap()
                .is_empty(),
            "browser frames wait for the provider to confirm the session"
        );
        assert_eq!(
            session
                .provider(&json!({"type":"session.updated"}))
                .unwrap(),
            vec![
                Effect::Client(json!({"type":"session.started"})),
                status("listening")
            ]
        );
        session
    }
    #[test]
    fn interrupt_suppresses_late_audio_and_close_is_terminal() {
        let mut session = ready();
        session
            .provider(&json!({"type":"response.created"}))
            .unwrap();
        assert_eq!(
            session
                .provider(&json!({"type":"response.audio.delta","delta":"AAAA"}))
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            session.client(&json!({"type":"interrupt"})).unwrap(),
            vec![
                Effect::Provider(json!({"type":"response.cancel"})),
                Effect::Client(json!({"type":"audio.interrupt"})),
                status("listening"),
            ]
        );
        assert!(
            session
                .provider(&json!({"type":"response.audio.delta","delta":"AAAA"}))
                .unwrap()
                .is_empty()
        );
        session.close("disconnect");
        assert!(
            session
                .client(&json!({"type":"audio","data":"a"}))
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    fn tool_calls_are_deduplicated_and_response_is_deferred() {
        let mut session = ready();
        let call = json!({"type":"response.function_call_arguments.done","call_id":"1","name":"tool","arguments":"{}"});
        assert_eq!(session.provider(&call).unwrap().len(), 3);
        assert!(session.provider(&call).unwrap().is_empty());
        session
            .provider(&json!({"type":"response.created"}))
            .unwrap();
        assert_eq!(session.tool_completed("1", "tool", "ok").unwrap().len(), 2);
        assert_eq!(
            session.provider(&json!({"type":"response.done"})).unwrap(),
            vec![Effect::Provider(json!({"type":"response.create"}))]
        );
    }
    #[test]
    fn truncation_is_bounded_by_the_audio_actually_relayed() {
        let mut session = ready();
        // 96 decoded bytes of 24 kHz PCM16 are 2 ms of audio.
        let delta = base64::engine::general_purpose::STANDARD.encode([0u8; 96]);
        session
            .provider(&json!({"type":"response.output_audio.delta","delta":delta,"item_id":"item_1","content_index":0}))
            .unwrap();
        let truncate = |end: i64| json!({"type":"audio.truncate","itemId":"item_1","contentIndex":0,"audioEndMs":end});
        assert!(session.client(&truncate(3)).unwrap().is_empty());
        assert!(
            session
                .client(&json!({"type":"audio.truncate","itemId":"item_1","contentIndex":1,"audioEndMs":1}))
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            session.client(&truncate(2)).unwrap(),
            vec![Effect::Provider(
                json!({"type":"conversation.item.truncate","item_id":"item_1","content_index":0,"audio_end_ms":2})
            )]
        );
        assert!(
            session.client(&truncate(1)).unwrap().is_empty(),
            "an item is truncated at most once"
        );
    }
    #[test]
    fn initial_text_starts_one_response_and_rejected_configuration_closes() {
        let mut session = ready();
        let effects = session
            .client(&json!({"type":"initial_text","text":"  hello  "}))
            .unwrap();
        assert_eq!(effects.len(), 4);
        assert!(
            matches!(&effects[0], Effect::SaveTranscript { message, publish: false }
            if message.role == TranscriptRole::User && message.content == "hello")
        );
        assert_eq!(
            effects[2],
            Effect::Provider(json!({"type":"response.create"}))
        );
        assert!(
            session
                .client(&json!({"type":"initial_text","text":"again"}))
                .unwrap()
                .is_empty()
        );

        let mut rejected = RealtimeSession::default();
        rejected.opened(json!({}));
        assert_eq!(
            rejected
                .provider(&json!({"type":"error","error":{"message":"bad session"}}))
                .unwrap(),
            vec![
                Effect::Client(json!({"type":"error","message":"bad session"})),
                Effect::Close {
                    code: 4003,
                    reason: "OpenAI rejected session configuration"
                },
            ]
        );
    }
}
