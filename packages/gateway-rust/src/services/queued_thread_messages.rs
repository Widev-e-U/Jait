//! Queued thread messages, ported from `routes/threads.ts`.
//!
//! Threads accept follow-up messages while a turn is running and persist them
//! under `queued_thread_messages`. Resuming a thread (or a turn finishing)
//! drains the queue in order, sending each head through the thread's normal
//! send/start path and requeueing it if dispatch fails.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const QUEUED_THREAD_MESSAGES_KEY: &str = "queued_thread_messages";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QueuedThreadMessage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub full_content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub referenced_files: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_segments: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    /// `None` means "absent: keep the thread's stored selection"; `Some(None)`
    /// means an explicit `null`: use the provider default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queued_at: Option<i64>,
}

/// Ordered per-thread queues. Kept as a vector of entries to preserve the
/// insertion order of the JavaScript record.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueuedThreadMessagesState {
    pub entries: Vec<(String, Vec<QueuedThreadMessage>)>,
}

impl QueuedThreadMessagesState {
    pub fn queue(&self, thread_id: &str) -> &[QueuedThreadMessage] {
        self.entries
            .iter()
            .find(|(id, _)| id == thread_id)
            .map(|(_, queue)| queue.as_slice())
            .unwrap_or(&[])
    }

    pub fn queue_mut(&mut self, thread_id: &str) -> &mut Vec<QueuedThreadMessage> {
        if let Some(index) = self.entries.iter().position(|(id, _)| id == thread_id) {
            return &mut self.entries[index].1;
        }
        self.entries.push((thread_id.to_owned(), Vec::new()));
        &mut self.entries.last_mut().expect("just pushed").1
    }

    pub fn enqueue(&mut self, thread_id: &str, message: QueuedThreadMessage) {
        self.queue_mut(thread_id).push(message);
    }

    pub fn requeue_front(&mut self, thread_id: &str, message: QueuedThreadMessage) {
        self.queue_mut(thread_id).insert(0, message);
    }

    /// Drop empty queues.
    pub fn normalize(&mut self) {
        self.entries
            .retain(|(id, queue)| !id.is_empty() && !queue.is_empty());
    }

    pub fn is_empty(&self) -> bool {
        self.entries.iter().all(|(_, queue)| queue.is_empty())
    }

    /// Select the first ready thread in order and remove its head message.
    /// `is_ready` receives the thread id and returns whether the thread exists,
    /// is not running, and has an owner.
    pub fn take_next(
        &mut self,
        mut is_ready: impl FnMut(&str) -> bool,
    ) -> Option<QueuedThreadSelection> {
        self.normalize();
        let index = self
            .entries
            .iter()
            .position(|(thread_id, queue)| !queue.is_empty() && is_ready(thread_id))?;
        let (thread_id, queue) = &mut self.entries[index];
        let message = queue.remove(0);
        let empty = queue.is_empty();
        let thread_id = thread_id.clone();
        if empty {
            self.entries.remove(index);
        }
        Some(QueuedThreadSelection { thread_id, message })
    }

    pub fn to_value(&self) -> Value {
        let mut map = serde_json::Map::new();
        for (thread_id, queue) in &self.entries {
            if thread_id.is_empty() || queue.is_empty() {
                continue;
            }
            map.insert(
                thread_id.clone(),
                Value::Array(queue.iter().map(message_to_value).collect()),
            );
        }
        if map.is_empty() {
            Value::Null
        } else {
            Value::Object(map)
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct QueuedThreadSelection {
    pub thread_id: String,
    pub message: QueuedThreadMessage,
}

fn string_field(record: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    record.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn array_field(record: &serde_json::Map<String, Value>, key: &str) -> Option<Vec<Value>> {
    record.get(key).and_then(Value::as_array).cloned()
}

fn parse_message(raw: &Value) -> Option<QueuedThreadMessage> {
    let record = raw.as_object()?;
    let content = string_field(record, "fullContent")
        .or_else(|| string_field(record, "content"))
        .unwrap_or_default();
    if content.trim().is_empty() {
        return None;
    }
    let stored_content = string_field(record, "content").unwrap_or_else(|| content.clone());
    let attachments = record
        .get("attachments")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        });
    let provider_id = string_field(record, "providerId").filter(|provider| !provider.is_empty());
    let model = match record.get("model") {
        None => None,
        Some(Value::String(value)) => Some(Some(value.clone())),
        Some(_) => Some(None),
    };
    let reasoning_effort = record
        .get("reasoningEffort")
        .map(crate::services::thread_defaults::normalize_reasoning_effort);
    Some(QueuedThreadMessage {
        id: string_field(record, "id"),
        content: stored_content,
        full_content: Some(content),
        display_content: string_field(record, "displayContent"),
        referenced_files: array_field(record, "referencedFiles"),
        display_segments: array_field(record, "displaySegments"),
        attachments,
        provider_id,
        model,
        reasoning_effort,
        queued_at: record.get("queuedAt").and_then(Value::as_i64),
    })
}

/// `parseQueuedThreadMessagesState`: drop malformed records and blank content.
pub fn parse_queued_thread_messages_state(raw: &Value) -> QueuedThreadMessagesState {
    let Some(object) = raw.as_object() else {
        return QueuedThreadMessagesState::default();
    };
    let mut state = QueuedThreadMessagesState::default();
    for (thread_id, queue) in object {
        if thread_id.is_empty() {
            continue;
        }
        let Some(queue) = queue.as_array() else {
            continue;
        };
        let parsed: Vec<QueuedThreadMessage> = queue.iter().filter_map(parse_message).collect();
        if !parsed.is_empty() {
            state.entries.push((thread_id.clone(), parsed));
        }
    }
    state.normalize();
    state
}

fn message_to_value(message: &QueuedThreadMessage) -> Value {
    let mut object = serde_json::Map::new();
    if let Some(id) = &message.id {
        object.insert("id".into(), json!(id));
    }
    object.insert("content".into(), json!(message.content));
    if let Some(full_content) = &message.full_content {
        object.insert("fullContent".into(), json!(full_content));
    }
    if let Some(display_content) = &message.display_content {
        object.insert("displayContent".into(), json!(display_content));
    }
    if let Some(referenced_files) = &message.referenced_files {
        object.insert("referencedFiles".into(), json!(referenced_files));
    }
    if let Some(display_segments) = &message.display_segments {
        object.insert("displaySegments".into(), json!(display_segments));
    }
    if let Some(attachments) = &message.attachments {
        object.insert("attachments".into(), json!(attachments));
    }
    if let Some(provider_id) = &message.provider_id {
        object.insert("providerId".into(), json!(provider_id));
    }
    if let Some(model) = &message.model {
        object.insert("model".into(), json!(model));
    }
    if let Some(reasoning_effort) = &message.reasoning_effort {
        object.insert("reasoningEffort".into(), json!(reasoning_effort));
    }
    if let Some(queued_at) = message.queued_at {
        object.insert("queuedAt".into(), json!(queued_at));
    }
    Value::Object(object)
}

impl QueuedThreadMessage {
    /// Message body sent to the thread send/start route. Preserves the
    /// explicit provider/model/effort picked while queueing so a follow-up
    /// after a quota failure still switches provider.
    pub fn dispatch_payload(&self) -> Value {
        let content = self.full_content.as_deref().unwrap_or(&self.content);
        let mut payload = serde_json::Map::new();
        payload.insert("message".into(), json!(content));
        payload.insert(
            "displayContent".into(),
            json!(self.display_content.as_deref().unwrap_or(&self.content)),
        );
        if let Some(referenced_files) = &self.referenced_files {
            payload.insert("referencedFiles".into(), json!(referenced_files));
        }
        if let Some(display_segments) = &self.display_segments {
            payload.insert("displaySegments".into(), json!(display_segments));
        }
        if let Some(attachments) = &self.attachments {
            payload.insert("attachments".into(), json!(attachments));
        }
        if let Some(provider_id) = &self.provider_id {
            payload.insert("providerId".into(), json!(provider_id));
        }
        if let Some(model) = &self.model {
            payload.insert("model".into(), json!(model));
        }
        if let Some(reasoning_effort) = &self.reasoning_effort {
            payload.insert("reasoningEffort".into(), json!(reasoning_effort));
        }
        Value::Object(payload)
    }

    /// Whether a queued message should be dispatched through `/send` (the
    /// thread already has a provider session) rather than `/start`.
    pub fn uses_send_route(provider_session_id: Option<&str>) -> bool {
        provider_session_id.is_some_and(|id| !id.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_prefers_full_content_and_drops_blank_entries() {
        let raw = json!({
            "thread-a": [
                {"id": "1", "content": "short", "fullContent": "full body", "queuedAt": 42},
                {"content": "   "},
                "not-an-object",
                {"content": "second", "model": null, "providerId": "p1"}
            ],
            "thread-empty": [],
            "": [{"content": "ignored"}]
        });
        let state = parse_queued_thread_messages_state(&raw);
        assert_eq!(state.entries.len(), 1);
        let queue = state.queue("thread-a");
        assert_eq!(queue.len(), 2);
        assert_eq!(queue[0].content, "short");
        assert_eq!(queue[0].full_content.as_deref(), Some("full body"));
        assert_eq!(queue[0].queued_at, Some(42));
        assert_eq!(queue[1].model, Some(None));
        assert_eq!(queue[1].reasoning_effort, None);
        assert_eq!(queue[1].provider_id.as_deref(), Some("p1"));
    }

    #[test]
    fn parse_keeps_absent_selection_distinct_from_null() {
        let raw = json!({
            "thread-a": [
                {"content": "keeps thread selection"},
                {"content": "uses provider default", "model": null, "reasoningEffort": null}
            ]
        });
        let state = parse_queued_thread_messages_state(&raw);
        let queue = state.queue("thread-a");
        assert_eq!(queue[0].model, None);
        assert_eq!(queue[0].reasoning_effort, None);
        assert_eq!(queue[1].model, Some(None));
        assert_eq!(queue[1].reasoning_effort, Some(None));
        let payload = queue[1].dispatch_payload();
        assert_eq!(payload["model"], Value::Null);
        assert_eq!(payload["reasoningEffort"], Value::Null);
        assert!(queue[0].dispatch_payload().get("model").is_none());
    }

    #[test]
    fn parse_normalizes_reasoning_and_clears_invalid_selection_types() {
        let raw = json!({
            "thread-a": [
                {"content": "trimmed", "model": 7, "reasoningEffort": "  High  "},
                {"content": "invalid", "reasoningEffort": "has space"}
            ]
        });
        let state = parse_queued_thread_messages_state(&raw);
        let queue = state.queue("thread-a");
        assert_eq!(queue[0].model, Some(None));
        assert_eq!(queue[0].reasoning_effort, Some(Some("High".to_string())));
        assert_eq!(queue[0].dispatch_payload()["model"], Value::Null);
        assert_eq!(queue[1].model, None);
        assert_eq!(queue[1].reasoning_effort, Some(None));
    }

    #[test]
    fn enqueue_roundtrips_metadata() {
        let mut state = QueuedThreadMessagesState::default();
        let message = QueuedThreadMessage {
            id: Some("m1".into()),
            content: "hello".into(),
            full_content: Some("hello full".into()),
            display_content: Some("hello display".into()),
            referenced_files: Some(vec![json!({"path": "a.ts"})]),
            display_segments: Some(vec![json!({"type": "text", "text": "hello"})]),
            attachments: Some(vec!["file-1".into()]),
            provider_id: Some("anthropic".into()),
            model: Some(Some("claude".into())),
            reasoning_effort: Some(Some("high".into())),
            queued_at: Some(1000),
        };
        state.enqueue("thread-a", message.clone());
        let value = state.to_value();
        let parsed = parse_queued_thread_messages_state(&value);
        assert_eq!(parsed.queue("thread-a"), &[message]);
        let payload = parsed.queue("thread-a")[0].dispatch_payload();
        assert_eq!(payload["message"], json!("hello full"));
        assert_eq!(payload["displayContent"], json!("hello display"));
        assert_eq!(payload["providerId"], json!("anthropic"));
        assert_eq!(payload["model"], json!("claude"));
        assert_eq!(payload["reasoningEffort"], json!("high"));
    }

    #[test]
    fn take_next_skips_unready_threads_and_keeps_order() {
        let raw = json!({
            "running-thread": [{"content": "wait"}],
            "ready-thread": [{"content": "first"}, {"content": "second"}]
        });
        let mut state = parse_queued_thread_messages_state(&raw);
        let first = state
            .take_next(|thread_id| thread_id == "ready-thread")
            .expect("ready thread selected");
        assert_eq!(first.thread_id, "ready-thread");
        assert_eq!(first.message.content, "first");
        assert_eq!(state.queue("ready-thread").len(), 1);
        assert_eq!(state.queue("running-thread").len(), 1);

        let second = state
            .take_next(|thread_id| thread_id == "ready-thread")
            .expect("second message selected");
        assert_eq!(second.message.content, "second");
        assert!(state.queue("ready-thread").is_empty());
        assert!(
            state
                .take_next(|thread_id| thread_id == "ready-thread")
                .is_none()
        );
        assert_eq!(state.queue("running-thread").len(), 1);
    }

    #[test]
    fn failed_dispatch_requeues_at_the_head() {
        let raw = json!({"thread-a": [{"content": "first"}, {"content": "second"}]});
        let mut state = parse_queued_thread_messages_state(&raw);
        let taken = state.take_next(|_| true).expect("selected");
        state.requeue_front(&taken.thread_id, taken.message);
        let queue = state.queue("thread-a");
        assert_eq!(queue[0].content, "first");
        assert_eq!(queue[1].content, "second");
    }

    #[test]
    fn empty_state_serializes_as_null_to_match_ts_normalize() {
        let empty = parse_queued_thread_messages_state(&json!(null));
        assert!(empty.is_empty());
        assert!(empty.to_value().is_null());

        let mut state = parse_queued_thread_messages_state(&json!({
            "thread-a": [{"content": "only"}]
        }));
        state.take_next(|_| true).expect("selected");
        assert!(state.to_value().is_null());
    }

    #[test]
    fn send_route_requires_a_provider_session() {
        assert!(QueuedThreadMessage::uses_send_route(Some("session-1")));
        assert!(!QueuedThreadMessage::uses_send_route(None));
        assert!(!QueuedThreadMessage::uses_send_route(Some("")));
    }
}
