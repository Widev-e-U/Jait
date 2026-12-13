//! Model-only recovery from durable, provider-owned stream events.
use super::chat_turn::TurnEvent;
use crate::{
    providers::{
        openai_stream::{OpenAiFunction, OpenAiToolCall},
        todo_result::extract_todo_result_items,
    },
    security::consent_executor::ToolResult,
};
use serde_json::{Value, json};
use std::collections::VecDeque;

const PROVIDER_HISTORY_ID_PREFIX: &str = "jait-provider-history-";

pub(super) const UNKNOWN_OUTCOME: &str =
    "The outcome is unknown. Verify any side effects before retrying.";

pub(super) fn excerpt(text: &str, bytes: usize) -> &str {
    &text[..text.floor_char_boundary(text.len().min(bytes))]
}

struct ProviderCall {
    log_id: i64,
    call_id: String,
    tool: String,
    command: Option<String>,
    output: String,
    result: Option<ToolResult>,
}

#[derive(Default)]
pub(super) struct ProviderHistory {
    calls: Vec<ProviderCall>,
    plan: Option<(i64, Vec<Value>)>,
}

impl ProviderHistory {
    pub(super) fn observe(&mut self, log_id: i64, frame: &Value) {
        if frame["type"] == "activity" && frame["kind"] == "plan" {
            if let Some(entries) = frame["payload"].as_array() {
                let items = entries.iter().filter_map(|entry| {
                    let title = entry["content"].as_str()?;
                    let status = match entry["status"].as_str()? {
                        "pending" => "not-started",
                        "in_progress" => "in-progress",
                        "completed" => return None,
                        _ => return None,
                    };
                    Some((title, status))
                }).take(10).enumerate().map(|(index, (title, status))| {
                    json!({"id": index + 1, "title": excerpt(title, 220), "status": status})
                }).collect();
                self.plan = Some((log_id, items));
            }
            return;
        }
        let Some(id) = frame["callId"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 512)
        else {
            return;
        };
        let kind = frame["type"].as_str();
        if !matches!(kind, Some("tool.start" | "tool.result" | "tool.output")) {
            return;
        }
        let call = match self.calls.iter().position(|call| call.call_id == id) {
            Some(index) => &mut self.calls[index],
            None if matches!(kind, Some("tool.start" | "tool.result")) => {
                if self.calls.len() == 32 {
                    self.calls.remove(0);
                }
                self.calls.push(ProviderCall {
                    log_id,
                    call_id: id.into(),
                    tool: String::new(),
                    command: None,
                    output: String::new(),
                    result: None,
                });
                self.calls.last_mut().expect("call just inserted")
            }
            None => return,
        };
        if let Some(tool) = frame["tool"].as_str().filter(|tool| !tool.is_empty()) {
            call.tool = excerpt(tool, 200).into();
        }
        match kind {
            Some("tool.start") => {
                if let Some(command) = frame["args"]["command"].as_str() {
                    call.command = Some(excerpt(command, 600).into());
                }
            }
            Some("tool.output") => {
                if let Some(content) = frame["content"].as_str() {
                    call.output.push_str(excerpt(
                        content,
                        1000usize.saturating_sub(call.output.len()),
                    ));
                }
            }
            Some("tool.result") => {
                if let Some(ok) = frame["ok"].as_bool() {
                    let data = &frame["data"];
                    let envelope = data
                        .get("structuredContent")
                        .or_else(|| data.get("result"))
                        .unwrap_or(data);
                    let result = envelope.get("data").unwrap_or(envelope);
                    let message = result["output"]
                        .as_str()
                        .or_else(|| {
                            (!call.output.trim().is_empty()).then_some(call.output.as_str())
                        })
                        .or_else(|| frame["message"].as_str())
                        .unwrap_or_default();
                    let evidence = envelope
                        .get("contextEvidence")
                        .or_else(|| data.get("contextEvidence"));
                    let items = if ok {
                        extract_todo_result_items(Some(&call.tool), result, &Value::Null)
                            .ok().flatten().map(|items| {
                                items.as_array().into_iter().flatten()
                                    .filter(|item| item["status"] != "completed").take(10)
                                    .map(|item| json!({"id": item["id"], "status": item["status"],
                                        "title": excerpt(item["title"].as_str().unwrap_or_default(), 220)}))
                                    .collect::<Vec<_>>()
                            })
                    } else {
                        None
                    };
                    call.log_id = log_id;
                    call.result = Some(ToolResult {
                        ok,
                        message: excerpt(message, 1000).into(),
                        data: Some(json!({
                            "providerCallId": id,
                            "items": items,
                            "exitCode": result["exitCode"].as_i64(),
                            "executionId": result["executionId"].as_str().map(|id| excerpt(id, 120)),
                            "terminalId": result["terminalId"].as_str().map(|id| excerpt(id, 120)),
                            "contextEvidence": evidence.and_then(|value| value["reference"].as_str())
                                .filter(|reference| reference.len() == 64 && reference.bytes().all(|byte| byte.is_ascii_hexdigit()))
                                .map(|reference| json!({"reference": reference})),
                        })),
                    });
                }
            }
            _ => {}
        }
    }

    pub(super) fn finish_turn(&mut self, history: &mut Vec<TurnEvent>) {
        let mut batch = Vec::new();
        for call in self.calls.drain(..) {
            let args = json!({"tool": call.tool, "command": call.command});
            let result = call.result.unwrap_or_else(|| ToolResult {
                ok: false,
                message: UNKNOWN_OUTCOME.into(),
                data: Some(json!({"providerCallId": call.call_id, "outcome": "unknown"})),
            });
            batch.push((call.log_id, "provider_tool", args, result));
        }
        if let Some((log_id, items)) = self.plan.take() {
            batch.push((
                log_id,
                "todo",
                json!({}),
                ToolResult {
                    ok: true,
                    message: "Provider plan recorded".into(),
                    data: Some(json!({"items": items})),
                },
            ));
        }
        if batch.is_empty() {
            return;
        }
        batch.sort_by_key(|(log_id, ..)| *log_id);
        let mut tool_calls = Vec::new();
        let mut results = Vec::new();
        for (log_id, name, args, result) in batch {
            // External providers can reuse their call IDs across process starts.
            let id = format!("{PROVIDER_HISTORY_ID_PREFIX}{log_id}");
            tool_calls.push(OpenAiToolCall {
                id: id.clone(),
                kind: "function".into(),
                function: OpenAiFunction {
                    name: name.into(),
                    arguments: args.to_string(),
                },
            });
            results.push(TurnEvent::Tool {
                tool_call_id: id,
                name: name.into(),
                result,
            });
        }
        history.push(TurnEvent::Assistant {
            content: String::new(),
            thinking: String::new(),
            tool_calls,
        });
        history.extend(results);
    }
}

/// ACP receives text instead of separate tool-role messages. Reuse the sanitized
/// provider history and give only its latest bounded records to the new agent.
pub(super) fn acp_tool_evidence(history: &[Value]) -> String {
    const MAX_RECORDS: usize = 12;
    const MAX_BYTES: usize = 16 * 1024;
    let mut calls = &[][..];
    let mut records = VecDeque::new();
    let mut bytes = 0;
    for message in history {
        match message["role"].as_str() {
            Some("assistant") => {
                calls = message["tool_calls"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default();
            }
            Some("tool") => {
                let Some(id) = message["tool_call_id"]
                    .as_str()
                    .filter(|id| id.starts_with(PROVIDER_HISTORY_ID_PREFIX))
                else {
                    continue;
                };
                let Some(call) = calls.iter().find(|call| call["id"] == id) else {
                    continue;
                };
                let (Some(arguments), Some(result)) = (
                    call["function"]["arguments"].as_str(),
                    message["content"].as_str(),
                ) else {
                    continue;
                };
                // Both strings were serialized by the gateway. A record occupies one
                // line, including when provider output contained newline characters.
                let record = format!("{{\"call\":{arguments},\"result\":{result}}}\n");
                if record.len() > MAX_BYTES {
                    continue;
                }
                bytes += record.len();
                records.push_back(record);
                while records.len() > MAX_RECORDS || bytes > MAX_BYTES {
                    bytes -= records
                        .pop_front()
                        .expect("over-budget evidence has records")
                        .len();
                }
            }
            _ => calls = &[],
        }
    }
    records.into_iter().collect()
}
