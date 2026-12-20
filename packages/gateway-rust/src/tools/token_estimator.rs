//! Lightweight context estimates compatible with the gateway's UTF-16 heuristic.
use crate::{contracts::bounded_json::json_utf16_len, services::storage::json_text};
use serde_json::{Value, json};
pub fn estimate_tokens(text: &str) -> usize {
    (text.encode_utf16().count() as f64 / 3.7).ceil() as usize
}
pub fn estimate_json_tokens(value: &Value) -> usize {
    let len = match value {
        Value::String(s) => s.encode_utf16().count(),
        _ => json_utf16_len(value),
    };
    len.div_ceil(4)
}
pub fn estimate_optional_json_tokens(value: Option<&Value>) -> usize {
    value.map_or(0, estimate_json_tokens)
}
pub fn estimate_message_tokens(message: &Value) -> usize {
    let content_tokens = match &message["content"] {
        Value::String(text) => estimate_tokens(text),
        Value::Array(parts) => parts
            .iter()
            .map(|part| match part["type"].as_str() {
                Some("text") => part["text"].as_str().map_or(0, estimate_tokens),
                // Estimate the image input without counting its base64 encoding.
                Some("image_url") => 1_024,
                _ => 0,
            })
            .sum(),
        _ => 0,
    };
    let mut tokens = 4 + content_tokens;
    for key in ["name", "tool_call_id"] {
        if let Some(s) = message[key].as_str() {
            tokens += estimate_tokens(s);
        }
    }
    // Native replay has already serialized the internal `thinking` field.
    if let Some(thinking) = message["thinking"]
        .as_str()
        .or_else(|| message["reasoning_content"].as_str())
    {
        tokens += estimate_tokens(thinking);
    }
    if let Some(calls) = message.get("tool_calls").filter(|v| !v.is_null()) {
        tokens += estimate_json_tokens(calls);
    }
    tokens
}
pub fn estimate_history_tokens(messages: &[Value]) -> usize {
    3 + messages.iter().map(estimate_message_tokens).sum::<usize>()
}
pub(crate) fn schema_cost(schema: &Value) -> usize {
    8 + estimate_json_tokens(schema)
}
pub(crate) fn schema_total(raw: usize) -> usize {
    if raw == 0 {
        return 0;
    }
    ((16 + raw) as f64 * 1.1).ceil() as usize
}
pub fn estimate_tool_schema_tokens(schemas: &[Value]) -> usize {
    schema_total(schemas.iter().map(schema_cost).sum())
}
fn number(n: f64) -> Value {
    let v = json!(n);
    serde_json::from_str(&json_text(&v)).expect("finite JSON number")
}
pub fn compute_context_usage(messages: &[Value], schemas: &[Value], context_window: f64) -> Value {
    let (mut system, mut history, mut results) = (0, 0, 0);
    for message in messages {
        let cost = estimate_message_tokens(message);
        match message["role"].as_str() {
            Some("system") => system += cost,
            Some("tool") => results += cost,
            _ => history += cost,
        }
    }
    let tools = estimate_tool_schema_tokens(schemas);
    let total = system + history + results + tools;
    let ratio = if context_window > 0.0 {
        (total as f64 / context_window).min(1.0)
    } else {
        0.0
    };
    json!({"system":system,"history":history,"toolResults":results,"tools":tools,"total":total,"limit":number(context_window),"ratio":number(ratio)})
}

#[cfg(test)]
mod multimodal_compatibility_tests {
    use super::*;

    #[test]
    fn array_content_counts_text_and_estimates_visual_input() {
        let parts = json!([
            {"type": "text", "text": "abcdefgh"},
            {"type": "image_url", "image_url": {"url": "data:image/png;base64,large"}},
            {"type": "text", "text": "hello"},
            {"type": "text", "text": 42}
        ]);
        let message = json!({"role": "user", "content": parts, "thinking": "🦀"});
        assert_eq!(estimate_message_tokens(&message), 1_034);
        assert_eq!(
            estimate_history_tokens(std::slice::from_ref(&message)),
            1_037
        );
        assert_eq!(
            compute_context_usage(&[message], &[], 4000.0)["history"],
            1_034
        );
        assert_eq!(estimate_message_tokens(&json!({"content": []})), 4);
        assert_eq!(estimate_message_tokens(&json!({"content": "🦀"})), 5);
    }
}
