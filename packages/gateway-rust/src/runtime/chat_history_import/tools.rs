//! Reconstruct paired historical calls without ever dispatching a tool.
use super::{TurnEvent, Value, excerpt, json};
use crate::{
    providers::openai_stream::{OpenAiFunction, OpenAiToolCall},
    security::consent_executor::ToolResult,
};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Replay {
    seen: HashSet<String>,
}

impl Replay {
    pub(super) fn append(
        &mut self,
        raw: &str,
        session: &str,
        message: &str,
        events: &mut Vec<TurnEvent>,
    ) {
        if self.seen.len() >= 32 {
            return;
        }
        let Ok(items) = serde_json::from_str::<Vec<Value>>(raw) else {
            return;
        };
        let mut calls = Vec::new();
        let mut results = Vec::new();
        for call in items.iter().rev() {
            if self.seen.len() >= 32 {
                break;
            }
            let (Some(id), Some(tool)) = (call["callId"].as_str(), call["tool"].as_str()) else {
                continue;
            };
            if id.is_empty()
                || id.len() > 512
                || !call["parentCallId"].is_null()
                || (id.starts_with("memory-") && tool == "memory.search")
                || (id.starts_with("skill-") && tool == "skill")
                || tool.is_empty()
                || tool.len() > 64
                || !tool
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
                || !self.seen.insert(id.into())
            {
                continue;
            }
            let name = tool.replace('.', "_");
            let args = call["args"]
                .as_object()
                .map(|map| Value::Object(map.clone()).to_string())
                .filter(|s| s.len() <= 4096)
                .unwrap_or_else(|| "{}".into());
            calls.push(OpenAiToolCall {
                id: id.into(),
                kind: "function".into(),
                function: OpenAiFunction {
                    name: name.clone(),
                    arguments: args,
                },
            });
            let result = if matches!(call["status"].as_str(), Some("pending" | "running"))
                || call["approvalState"] == "pending"
                || !call["ok"].is_boolean()
            {
                ToolResult {
                    ok: false,
                    message: crate::runtime::chat_recovery::UNKNOWN_OUTCOME.into(),
                    data: Some(json!({"outcome":"unknown"})),
                }
            } else {
                let detail = call["message"].as_str().unwrap_or_default();
                let payload = if call["data"].is_null() {
                    &call["output"]
                } else {
                    &call["data"]
                };
                let data = if self.seen.len() <= 4 && payload.to_string().len() <= 4096 {
                    (!payload.is_null()).then(|| payload.clone())
                } else {
                    Some(
                        json!({"trace":{"tool":"chat.traces","args":{"chatId":session,"messageId":message,"callId":id,"includeThreads":false,"includeToolCalls":true},"messageId":message,"callId":id}}),
                    )
                };
                ToolResult {
                    ok: call["ok"] == true,
                    message: excerpt(detail, 512).into(),
                    data,
                }
            };
            results.push(TurnEvent::Tool {
                tool_call_id: id.into(),
                name,
                result,
            });
        }
        if !calls.is_empty() {
            calls.reverse();
            events.push(TurnEvent::Assistant {
                content: String::new(),
                thinking: String::new(),
                tool_calls: calls,
            });
            events.extend(results.into_iter().rev());
        }
    }
}
